//! Driving SwiftPM: reading the app's package, and building its products as executables.
//!
//! An app or extension is a library product of the user's package. The Swift implementation
//! wraps each one in a Swift Build application target that links the product into an otherwise
//! empty executable. Here the wrapper is a generated package next to the build, with one
//! executable target per bundle depending on the product, built by `swift build` with the Swift
//! SDK from [`super::sdk`].

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::sdk::write_if_changed;
use crate::toolchain::Swift;

/// A library product of the root package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryProduct {
    pub name: String,
    /// `automatic`, `static` or `dynamic`.
    pub kind: String,
    pub targets: Vec<String>,
}

/// Where the files of a target are, as its manifest says.
#[derive(Debug, Clone, Default)]
pub struct TargetFiles {
    pub name: String,
    pub path: Option<String>,
    pub exclude: Vec<String>,
    /// Resources copied as they are, `.copy("x")`.
    pub copied: Vec<String>,
}

/// What the build needs from `swift package dump-package`.
#[derive(Debug, Clone)]
pub struct PackageDescription {
    pub name: String,
    /// The iOS deployment target the manifest declares, if any.
    pub ios_deployment_target: Option<String>,
    /// The same for watchOS.
    pub watchos_deployment_target: Option<String>,
    pub products: Vec<LibraryProduct>,
    /// Targets with resources, which SwiftPM puts in `<package>_<target>.bundle`.
    pub targets_with_resources: Vec<String>,
    /// Each target's dependencies on other targets of the package, by name.
    pub target_dependencies: Vec<(String, Vec<String>)>,
    pub targets: Vec<TargetFiles>,
}

/// SwiftPM's default iOS deployment target when a manifest declares none.
pub const DEFAULT_IOS_DEPLOYMENT_TARGET: &str = "12.0";

impl PackageDescription {
    pub fn load(swift: &Swift, package_dir: &Path) -> Result<Self> {
        let output = swift
            .swiftpm("package")
            .args(["dump-package", "--package-path"])
            .arg(package_dir)
            .stderr(Stdio::inherit())
            .output()
            .with_context(|| format!("Could not run {}", swift.exe.display()))?;
        if !output.status.success() {
            bail!(
                "swift package dump-package failed ({}, {})",
                output.status,
                swift.exe.display()
            );
        }
        Self::parse(&output.stdout)
    }

    pub fn parse(json: &[u8]) -> Result<Self> {
        let root: Value = serde_json::from_slice(json)
            .context("swift package dump-package: unexpected output")?;
        let name = root["name"]
            .as_str()
            .context("Package has no name")?
            .to_owned();
        let deployment_target = |name: &str| {
            let platforms = root["platforms"].as_array()?;
            let platform = platforms.iter().find(|p| p["platformName"] == name)?;
            platform["version"].as_str().map(str::to_owned)
        };
        let products = root["products"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let library = p["type"].get("library")?;
                Some(LibraryProduct {
                    name: p["name"].as_str()?.to_owned(),
                    kind: library[0].as_str().unwrap_or("automatic").to_owned(),
                    targets: p["targets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|t| t.as_str().map(str::to_owned))
                        .collect(),
                })
            })
            .collect();
        let targets = root["targets"].as_array().cloned().unwrap_or_default();
        let targets_with_resources = targets
            .iter()
            .filter(|t| t["resources"].as_array().is_some_and(|r| !r.is_empty()))
            .filter_map(|t| t["name"].as_str().map(str::to_owned))
            .collect();
        let files = targets
            .iter()
            .filter_map(|t| {
                let text = |v: &Value| v.as_str().map(str::to_owned);
                let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
                Some(TargetFiles {
                    name: text(&t["name"])?,
                    path: text(&t["path"]),
                    exclude: list(&t["exclude"]).iter().filter_map(text).collect(),
                    copied: list(&t["resources"])
                        .iter()
                        .filter(|r| r["rule"].get("copy").is_some())
                        .filter_map(|r| text(&r["path"]))
                        .collect(),
                })
            })
            .collect();
        let target_dependencies = targets
            .iter()
            .filter_map(|t| {
                let deps = t["dependencies"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|d| {
                        // {"byName": ["X", null]} or {"target": ["X", null]}
                        d.get("byName").or_else(|| d.get("target"))?[0]
                            .as_str()
                            .map(str::to_owned)
                    })
                    .collect();
                Some((t["name"].as_str()?.to_owned(), deps))
            })
            .collect();
        Ok(Self {
            name,
            ios_deployment_target: deployment_target("ios"),
            watchos_deployment_target: deployment_target("watchos"),
            products,
            targets_with_resources,
            target_dependencies,
            targets: files,
        })
    }

    /// The library product named `expected`, or the only one (`SwiftPMBuildDescriber.libraryProduct`).
    pub fn library_product(&self, expected: Option<&str>) -> Result<&LibraryProduct> {
        let product = match expected {
            Some(name) => self
                .products
                .iter()
                .find(|p| p.name == name)
                .with_context(|| format!("Could not find library product '{name}'"))?,
            None => match self.products.as_slice() {
                [] => bail!("Could not find any library products in main target"),
                [only] => only,
                _ => bail!(
                    "Found multiple library products in main target; specify 'product' in compote.yml"
                ),
            },
        };
        if product.kind == "dynamic" {
            bail!(
                "Library product '{}' is dynamic: the Rust implementation builds apps from automatic or static products only.",
                product.name
            );
        }
        Ok(product)
    }

    /// The targets of this package that `product` links.
    pub fn linked_targets(&self, product: &LibraryProduct) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        let mut pending = product.targets.clone();
        while let Some(target) = pending.pop() {
            if seen.contains(&target) {
                continue;
            }
            if let Some((_, deps)) = self.target_dependencies.iter().find(|(t, _)| *t == target) {
                pending.extend(deps.iter().cloned());
            }
            seen.push(target);
        }
        seen
    }

    /// Resource bundles SwiftPM produces for the targets `product` links, in this package.
    pub fn resource_bundles(&self, product: &LibraryProduct) -> Vec<String> {
        let mut bundles: Vec<String> = self
            .linked_targets(product)
            .into_iter()
            .filter(|t| self.targets_with_resources.contains(t))
            .map(|t| format!("{}_{}.bundle", self.name, t))
            .collect();
        bundles.sort();
        bundles
    }
}

/// One executable to build: a bundle's product linked into an executable target.
#[derive(Debug, Clone)]
pub struct WrapperTarget {
    /// `DemoApp-App` or `DemoAppWidget-Extension`.
    pub name: String,
    /// `None` for the container of a watch-only app, which does nothing.
    pub product: Option<String>,
    pub is_extension: bool,
}

/// A Swift string literal.
pub fn swift_string(s: &str) -> Result<String> {
    if s.chars().any(char::is_control) {
        bail!("Unsupported character in {s:?}");
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

/// Linker flags of the Swift implementation's application and app extension targets.
fn linker_flags(is_extension: bool) -> Vec<&'static str> {
    let mut flags = vec![
        "-Xlinker",
        "-rpath",
        "-Xlinker",
        "@executable_path/Frameworks",
        "-Xlinker",
        "-dead_strip",
        "-Xclang-linker",
        "-rdynamic",
        // Signed afterwards, like the Swift implementation's codesign step.
        "-Xlinker",
        "-no_adhoc_codesign",
    ];
    if is_extension {
        flags.extend([
            "-Xlinker",
            "-rpath",
            "-Xlinker",
            "@executable_path/../../Frameworks",
            "-Xlinker",
            "-e",
            "-Xlinker",
            "_NSExtensionMain",
            "-Xlinker",
            "-application_extension",
            // Swift Build links extensions with clang and -fobjc-link-runtime.
            "-Xlinker",
            "-lobjc",
        ]);
    }
    flags
}

/// The generated wrapper package's manifest. `deployment_target` is a platform of SwiftPM's
/// (`iOS`, `watchOS`) and a version.
pub fn wrapper_manifest(
    package_dir: &Path,
    deployment_target: Option<(&str, &str)>,
    targets: &[WrapperTarget],
) -> Result<String> {
    let identity = package_dir
        .file_name()
        .and_then(|n| n.to_str())
        .context("Package directory has no name")?
        .to_lowercase();
    let platforms = match deployment_target {
        Some((name, v)) => format!("\n    platforms: [.{name}({})],", swift_string(v)?),
        None => String::new(),
    };
    let mut target_decls = String::new();
    for t in targets {
        let flags = linker_flags(t.is_extension)
            .iter()
            .map(|f| swift_string(f))
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        let product = match &t.product {
            Some(product) => format!(
                ".product(name: {}, package: {})",
                swift_string(product)?,
                swift_string(&identity)?
            ),
            None => String::new(),
        };
        target_decls += &format!(
            "        .executableTarget(\n            name: {name},\n            dependencies: [{product}],\n            path: {name},\n            linkerSettings: [.unsafeFlags([{flags}])]\n        ),\n",
            name = swift_string(&t.name)?,
        );
    }
    let dependencies = if targets.iter().any(|t| t.product.is_some()) {
        let path = swift_string(&package_dir.to_string_lossy())?;
        format!("[.package(path: {path})]")
    } else {
        "[]".to_owned()
    };
    Ok(format!(
        "// swift-tools-version: 6.0\n// Generated by compote to build the app's products as executables. Do not edit.\n\nimport PackageDescription\n\nlet package = Package(\n    name: \"CompoteBuild\",{platforms}\n    dependencies: {dependencies},\n    targets: [\n{target_decls}    ]\n)\n",
    ))
}

/// Writes the wrapper package in `directory`: its manifest and one C source per target, empty
/// unless the target has no product to take `main` from.
pub fn write_wrapper(directory: &Path, manifest: &str, targets: &[WrapperTarget]) -> Result<()> {
    std::fs::create_dir_all(directory)?;
    write_if_changed(&directory.join("Package.swift"), manifest.as_bytes())?;
    for t in targets {
        let dir = directory.join(&t.name);
        std::fs::create_dir_all(&dir)?;
        let source: &[u8] = match t.product {
            Some(_) => b"",
            None => b"int main(void) { return 0; }\n",
        };
        write_if_changed(&dir.join("empty.c"), source)?;
    }
    Ok(())
}

pub struct SwiftBuild<'a> {
    pub swift: &'a Swift,
    pub package_dir: &'a Path,
    pub swift_sdks: &'a Path,
    pub triple: &'a str,
    pub release: bool,
    pub verbose: bool,
    /// Where to keep the compiled Clang and Swift modules of the SDK, instead of the package's
    /// own build directory.
    pub module_cache: Option<&'a Path>,
}

/// lld prints this for every iOS link; the Swift implementation's builds hide it too.
const LLD_PLATFORM_WARNING: &str = "does not support linking for platform iOS";

impl SwiftBuild<'_> {
    fn command(&self) -> Command {
        let mut cmd = self.swift.swiftpm("build");
        cmd
            // SwiftPM's Swift Build backend doesn't know the Darwin platforms on Linux.
            .args(["--build-system", "native"])
            .arg("--package-path")
            .arg(self.package_dir)
            .arg("--swift-sdks-path")
            .arg(self.swift_sdks)
            .args(["--swift-sdk", self.triple])
            .args(["-c", if self.release { "release" } else { "debug" }]);
        if let Some(cache) = self.module_cache {
            cmd.args(["-Xswiftc", "-module-cache-path", "-Xswiftc"])
                .arg(cache)
                .arg("-Xcc")
                .arg(format!("-fmodules-cache-path={}", cache.display()));
        }
        cmd
    }

    /// Builds every wrapper target, printing SwiftPM's output.
    pub fn run(&self) -> Result<()> {
        let mut cmd = self.command();
        if self.verbose {
            cmd.arg("-v");
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Could not run {}", self.swift.exe.display()))?;
        let verbose = self.verbose;
        let forward = move |stream: Box<dyn Read + Send>, to_stderr: bool| {
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if !verbose
                        && (line.contains(LLD_PLATFORM_WARNING)
                            || line.contains("'--build-system native' has been deprecated"))
                    {
                        continue;
                    }
                    if to_stderr {
                        eprintln!("{line}");
                    } else {
                        println!("{line}");
                    }
                }
            })
        };
        let out = forward(Box::new(child.stdout.take().unwrap()), false);
        let err = forward(Box::new(child.stderr.take().unwrap()), true);
        let status = child.wait()?;
        let _ = out.join();
        let _ = err.join();
        if !status.success() {
            bail!("Build failed");
        }
        Ok(())
    }

    /// The directory holding the built executables.
    pub fn bin_path(&self) -> Result<PathBuf> {
        let output = self
            .command()
            .arg("--show-bin-path")
            .stderr(Stdio::null())
            .output()?;
        if !output.status.success() {
            bail!("swift build --show-bin-path failed");
        }
        let path = String::from_utf8(output.stdout)?
            .lines()
            .last()
            .unwrap_or("")
            .trim()
            .to_owned();
        Ok(PathBuf::from(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDGET_DUMP: &str = r#"{
      "name": "DemoWidget",
      "platforms": [{"options": [], "platformName": "ios", "version": "17.0"},
                    {"options": [], "platformName": "watchos", "version": "10.0"}],
      "products": [
        {"name": "DemoWidget", "settings": [], "targets": ["DemoWidget"], "type": {"library": ["automatic"]}},
        {"name": "DemoWidgetWidget", "settings": [], "targets": ["DemoWidgetWidget"], "type": {"library": ["automatic"]}},
        {"name": "Tool", "settings": [], "targets": ["Tool"], "type": {"executable": null}}
      ],
      "targets": [
        {"name": "DemoWidget", "type": "regular", "dependencies": [{"byName": ["Shared", null]}], "resources": []},
        {"name": "DemoWidgetWidget", "type": "regular", "dependencies": [], "resources": []},
        {"name": "Shared", "type": "regular", "dependencies": [], "resources": [{"path": "Media", "rule": {"copy": {}}}]}
      ]
    }"#;

    #[test]
    fn parses_dump_package() {
        let pkg = PackageDescription::parse(WIDGET_DUMP.as_bytes()).unwrap();
        assert_eq!(pkg.name, "DemoWidget");
        assert_eq!(pkg.ios_deployment_target.as_deref(), Some("17.0"));
        assert_eq!(pkg.watchos_deployment_target.as_deref(), Some("10.0"));
        assert_eq!(
            pkg.products.len(),
            2,
            "executable products are not library products"
        );
        assert_eq!(
            pkg.library_product(Some("DemoWidget")).unwrap().targets,
            vec!["DemoWidget"]
        );
        assert_eq!(
            pkg.library_product(None).unwrap_err().to_string(),
            "Found multiple library products in main target; specify 'product' in compote.yml"
        );
        assert_eq!(
            pkg.library_product(Some("Nope")).unwrap_err().to_string(),
            "Could not find library product 'Nope'"
        );
        let app = pkg.library_product(Some("DemoWidget")).unwrap().clone();
        assert_eq!(pkg.resource_bundles(&app), vec!["DemoWidget_Shared.bundle"]);
        let ext = pkg
            .library_product(Some("DemoWidgetWidget"))
            .unwrap()
            .clone();
        assert!(pkg.resource_bundles(&ext).is_empty());
    }

    #[test]
    fn manifest_wraps_products() {
        let manifest = wrapper_manifest(
            Path::new("/home/me/Demo Widget"),
            Some(("iOS", "17.0")),
            &[
                WrapperTarget {
                    name: "DemoWidget-App".into(),
                    product: Some("DemoWidget".into()),
                    is_extension: false,
                },
                WrapperTarget {
                    name: "DemoWidgetWidget-Extension".into(),
                    product: Some("DemoWidgetWidget".into()),
                    is_extension: true,
                },
            ],
        )
        .unwrap();
        assert!(manifest.contains("platforms: [.iOS(\"17.0\")]"));
        assert!(manifest.contains(".package(path: \"/home/me/Demo Widget\")"));
        assert!(manifest.contains(".product(name: \"DemoWidget\", package: \"demo widget\")"));
        assert!(manifest.contains("\"_NSExtensionMain\""));
        assert_eq!(manifest.matches("_NSExtensionMain").count(), 1);

        // The container of a watch-only app needs nothing of the package.
        let container = WrapperTarget {
            name: "W-App".into(),
            product: None,
            is_extension: false,
        };
        let manifest = wrapper_manifest(
            Path::new("/home/me/W"),
            Some(("iOS", "15.0")),
            std::slice::from_ref(&container),
        )
        .unwrap();
        assert!(!manifest.contains(".package(") && !manifest.contains(".product("));
        let dir = tempfile::tempdir().unwrap();
        write_wrapper(dir.path(), &manifest, &[container]).unwrap();
        let source = std::fs::read_to_string(dir.path().join("W-App/empty.c")).unwrap();
        assert!(source.contains("int main"));

        assert!(swift_string("a\nb").is_err());
        assert_eq!(swift_string(r#"C:\a"b"#).unwrap(), r#""C:\\a\"b""#);
    }
}
