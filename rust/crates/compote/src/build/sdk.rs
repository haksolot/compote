//! The Darwin SDK installed by `compote sdk install`, and the Swift SDK generated from it.
//!
//! The Swift implementation hands the SDK to Swift Build; this implementation drives SwiftPM
//! instead, through a Swift SDK bundle (`swift-sdk.json`, `toolset.json`) written next to the
//! build. Its settings are those of `BuildCoordinator.makeBuildRequest` on Linux.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::json;

/// Values Swift Build uses for the Xcode version when it runs without Xcode, as it does on
/// Linux: they are what the Swift implementation writes in DTXcode and DTXcodeBuild.
pub const XCODE_VERSION_ACTUAL: &str = "10989";
pub const XCODE_PRODUCT_BUILD_VERSION: &str = "99T999";
/// Swift Build's default GCC_VERSION, written in DTCompiler.
pub const GCC_VERSION: &str = "com.apple.compilers.llvm.clang.1_0";

/// `$XDG_CONFIG_HOME/compote` when `XDG_CONFIG_HOME` is absolute, else `~/.config/compote`,
/// as in the Swift implementation's `PersistentDirectoryProvider`; `%APPDATA%\compote` on
/// Windows, as compote-device resolves it.
pub fn persistent_directory() -> Result<PathBuf> {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty())
    {
        return Ok(PathBuf::from(appdata).join("compote"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        let xdg = PathBuf::from(xdg);
        if xdg.is_absolute() {
            return Ok(xdg.join("compote"));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .context("Neither HOME nor USERPROFILE is set")?;
    Ok(PathBuf::from(home).join(".config").join("compote"))
}

/// Where the Darwin SDK is installed. An install or an update cut short in the middle of its
/// swap is undone first, so that the former SDK stays usable.
pub fn installed_bundle() -> Result<PathBuf> {
    let bundle = persistent_directory()?.join(crate::sdk::BUNDLE);
    crate::sdk::swap::recover(&bundle);
    crate::sdk::swap::recover(&bundle.join("toolset"));
    Ok(bundle)
}

/// The iPhoneOS platform of the installed Darwin SDK.
#[derive(Debug, Clone)]
pub struct DarwinSdk {
    pub bundle: PathBuf,
    pub developer_dir: PathBuf,
    pub sdk_dir: PathBuf,
    /// `iphoneos27.3`
    pub canonical_name: String,
    pub sdk_build: String,
    pub platform_build: String,
    /// The platform's `AdditionalInfo`: Info.plist keys added to every bundle.
    pub additional_info: plist::Dictionary,
    /// Device families the SDK supports (1 = iPhone, 2 = iPad).
    pub device_families: Vec<i64>,
}

fn read_dict(path: &Path) -> Result<plist::Dictionary> {
    plist::Value::from_file(path)
        .with_context(|| format!("Could not read {}", path.display()))?
        .into_dictionary()
        .with_context(|| format!("{} is not a dictionary", path.display()))
}

fn string_at(dict: &plist::Dictionary, key: &str, path: &Path) -> Result<String> {
    dict.get(key)
        .and_then(|v| v.as_string())
        .map(str::to_owned)
        .with_context(|| format!("{} has no {key}", path.display()))
}

impl DarwinSdk {
    pub fn installed() -> Result<Self> {
        let bundle = installed_bundle()?;
        if !bundle.is_dir() {
            bail!(
                "Darwin SDK not installed (looked in {}). Run `compote sdk install` first.",
                bundle.display()
            );
        }
        Self::load(bundle)
    }

    pub fn load(bundle: PathBuf) -> Result<Self> {
        let developer_dir = bundle.join("Xcode.app/Contents/Developer");
        let platform_dir = developer_dir.join("Platforms/iPhoneOS.platform");
        let sdk_dir = platform_dir.join("Developer/SDKs/iPhoneOS.sdk");

        let settings_path = sdk_dir.join("SDKSettings.plist");
        let settings = read_dict(&settings_path)?;
        let canonical_name = string_at(&settings, "CanonicalName", &settings_path)?;
        let device_families = settings
            .get("SupportedTargets")
            .and_then(|t| t.as_dictionary())
            .and_then(|t| t.get("iphoneos"))
            .and_then(|t| t.as_dictionary())
            .and_then(|t| t.get("DeviceFamilies"))
            .and_then(|f| f.as_array())
            .map(|families| {
                families
                    .iter()
                    .filter_map(|f| {
                        f.as_dictionary()?
                            .get("Identifier")?
                            .as_string()?
                            .parse()
                            .ok()
                    })
                    .collect()
            })
            .unwrap_or_else(|| vec![1, 2]);

        let version_path = sdk_dir.join("System/Library/CoreServices/SystemVersion.plist");
        let sdk_build = string_at(
            &read_dict(&version_path)?,
            "ProductBuildVersion",
            &version_path,
        )?;
        let platform_version_path = platform_dir.join("version.plist");
        let platform_build = read_dict(&platform_version_path)
            .ok()
            .and_then(|d| d.get("ProductBuildVersion")?.as_string().map(str::to_owned))
            .unwrap_or_else(|| sdk_build.clone());

        let platform_info_path = platform_dir.join("Info.plist");
        let additional_info = read_dict(&platform_info_path)?
            .get("AdditionalInfo")
            .and_then(|v| v.as_dictionary())
            .cloned()
            .unwrap_or_default();

        Ok(Self {
            bundle,
            developer_dir,
            sdk_dir,
            canonical_name,
            sdk_build,
            platform_build,
            additional_info,
            device_families,
        })
    }

    pub fn toolset_bin(&self) -> PathBuf {
        self.bundle.join("toolset/bin")
    }

    pub fn swift_resources(&self) -> PathBuf {
        self.developer_dir
            .join("Toolchains/XcodeDefault.xctoolchain/usr/lib/swift")
    }

    /// `swiftc` flags every compilation with this SDK needs.
    pub fn swift_flags(&self) -> Vec<String> {
        let bin = self.toolset_bin();
        let exe = std::env::consts::EXE_SUFFIX;
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let mut options: Vec<String> = vec![
            // Cross-import overlays are on by default in Apple Swift, off in OSS Swift.
            "-Xfrontend".into(),
            "-enable-cross-import-overlays".into(),
        ];
        // OpenAppleMacrosServer reimplements Apple's proprietary macros (sdk/macros.rs): without
        // it, @State, #Preview and the other Apple macros do not expand.
        let macros = bin.join(format!("OpenAppleMacrosServer{exe}"));
        if macros.is_file() {
            options.push("-external-plugin-path".into());
            options.push(format!(
                "{}#{}",
                path(&self.bundle.join("toolset/plugins")),
                path(&macros)
            ));
        }
        options
    }

    /// Writes a Swift SDK bundle for `triple` under `directory`, returning the directory to pass
    /// to `swift build --swift-sdks-path`. Rewritten only when its contents change, so that
    /// SwiftPM's incremental state survives. SwiftPM makes static libraries with `archiver`,
    /// which it calls as `ar`: a build that makes none can do without.
    pub fn write_swift_sdk(
        &self,
        directory: &Path,
        triple: &str,
        archiver: Option<&Path>,
    ) -> Result<PathBuf> {
        let bundle = directory.join("darwin.artifactbundle");
        std::fs::create_dir_all(&bundle)?;
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let bin = self.toolset_bin();

        let info = json!({
            "schemaVersion": "1.0",
            "artifacts": {
                "darwin": { "type": "swiftSDK", "version": "1", "variants": [{ "path": "." }] }
            }
        });
        let sdk = json!({
            "schemaVersion": "4.0",
            "targetTriples": {
                triple: {
                    "sdkRootPath": path(&self.sdk_dir),
                    "swiftResourcesPath": path(&self.swift_resources()),
                    "includeSearchPaths": [],
                    "librarySearchPaths": [],
                    "toolsetPaths": ["toolset.json"]
                }
            }
        });
        let exe = std::env::consts::EXE_SUFFIX;
        let mut options = self.swift_flags();
        options.extend([
            // Link with the SDK's ld64.lld, as Swift Build's ALTERNATE_LINKER_PATH does.
            "-use-ld=lld".into(),
            "-Xclang-linker".into(),
            format!("--ld-path={}", path(&bin.join(format!("ld64.lld{exe}")))),
            // With swiftc as the linker driver, clang only reads the SDK version
            // (LC_BUILD_VERSION.sdk) from -isysroot, not --sysroot.
            "-Xclang-linker".into(),
            "-isysroot".into(),
            "-Xclang-linker".into(),
            path(&self.sdk_dir),
        ]);
        let toolset = json!({
            "schemaVersion": "1.0",
            "rootPath": path(&bin),
            "swiftCompiler": { "extraCLIOptions": options },
            "librarian": { "path": archiver.map_or_else(|| "llvm-lib".to_owned(), path) }
        });
        for (name, value) in [
            ("info.json", info),
            ("swift-sdk.json", sdk),
            ("toolset.json", toolset),
        ] {
            write_if_changed(
                &bundle.join(name),
                serde_json::to_string_pretty(&value)?.as_bytes(),
            )?;
        }
        Ok(directory.to_owned())
    }
}

pub fn write_if_changed(path: &Path, contents: &[u8]) -> Result<()> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents).with_context(|| format!("Could not write {}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal Darwin SDK layout with the metadata files the build reads.
    pub fn fake_sdk(root: &Path) -> DarwinSdk {
        let bundle = root.join("darwin.xtoolsdk");
        let platform = bundle.join("Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform");
        let sdk = platform.join("Developer/SDKs/iPhoneOS.sdk");
        std::fs::create_dir_all(sdk.join("System/Library/CoreServices")).unwrap();
        let write = |path: PathBuf, value: plist::Value| value.to_file_xml(path).unwrap();
        let mut family = plist::Dictionary::new();
        family.insert("Identifier".into(), "1".into());
        let mut pad = plist::Dictionary::new();
        pad.insert("Identifier".into(), "2".into());
        let mut iphoneos = plist::Dictionary::new();
        iphoneos.insert(
            "DeviceFamilies".into(),
            plist::Value::Array(vec![family.into(), pad.into()]),
        );
        let mut targets = plist::Dictionary::new();
        targets.insert("iphoneos".into(), iphoneos.into());
        let mut settings = plist::Dictionary::new();
        settings.insert("CanonicalName".into(), "iphoneos27.3".into());
        settings.insert("SupportedTargets".into(), targets.into());
        write(sdk.join("SDKSettings.plist"), settings.into());
        let mut version = plist::Dictionary::new();
        version.insert("ProductBuildVersion".into(), "24C60".into());
        write(
            sdk.join("System/Library/CoreServices/SystemVersion.plist"),
            version.clone().into(),
        );
        write(platform.join("version.plist"), version.into());
        let mut additional = plist::Dictionary::new();
        for (k, v) in [
            ("DTXcodeBuild", "$(XCODE_PRODUCT_BUILD_VERSION)"),
            ("DTPlatformVersion", "27.3"),
            ("DTCompiler", "$(GCC_VERSION)"),
            ("DTSDKName", "$(SDK_NAME)"),
            ("BuildMachineOSBuild", "$(MAC_OS_X_PRODUCT_BUILD_VERSION)"),
            ("DTPlatformName", "iphoneos"),
            ("DTXcode", "$(XCODE_VERSION_ACTUAL)"),
            ("DTPlatformBuild", "$(PLATFORM_PRODUCT_BUILD_VERSION)"),
            ("DTSDKBuild", "$(SDK_PRODUCT_BUILD_VERSION)"),
            ("MinimumOSVersion", "$($(DEPLOYMENT_TARGET_SETTING_NAME))"),
        ] {
            additional.insert(k.into(), v.into());
        }
        additional.insert(
            "CFBundleSupportedPlatforms".into(),
            plist::Value::Array(vec!["iPhoneOS".into()]),
        );
        let mut info = plist::Dictionary::new();
        info.insert("AdditionalInfo".into(), additional.into());
        write(platform.join("Info.plist"), info.into());
        DarwinSdk::load(bundle).unwrap()
    }

    #[test]
    fn loads_sdk_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        assert_eq!(sdk.canonical_name, "iphoneos27.3");
        assert_eq!(sdk.sdk_build, "24C60");
        assert_eq!(sdk.device_families, vec![1, 2]);
        assert!(sdk.additional_info.contains_key("DTSDKName"));
    }

    #[test]
    fn writes_swift_sdk_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let out = sdk
            .write_swift_sdk(&dir.path().join("sdks"), "arm64-apple-ios", None)
            .unwrap();
        let bundle = out.join("darwin.artifactbundle");
        let swift_sdk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(bundle.join("swift-sdk.json")).unwrap()).unwrap();
        let triple = &swift_sdk["targetTriples"]["arm64-apple-ios"];
        assert!(
            triple["sdkRootPath"]
                .as_str()
                .unwrap()
                .ends_with("iPhoneOS.sdk")
        );
        let toolset = std::fs::read_to_string(bundle.join("toolset.json")).unwrap();
        assert!(toolset.contains(&format!("ld64.lld{}", std::env::consts::EXE_SUFFIX)));
        assert!(toolset.contains("-isysroot"));
        // No OpenAppleMacrosServer in the toolset: no plugin path.
        assert!(!toolset.contains("-external-plugin-path"));

        let bin = sdk.toolset_bin();
        std::fs::create_dir_all(&bin).unwrap();
        let server = format!("OpenAppleMacrosServer{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(bin.join(&server), b"").unwrap();
        sdk.write_swift_sdk(&dir.path().join("sdks"), "arm64-apple-ios", None)
            .unwrap();
        let toolset = std::fs::read_to_string(bundle.join("toolset.json")).unwrap();
        assert!(toolset.contains("-external-plugin-path"));
        assert!(toolset.contains(&server));
    }
}
