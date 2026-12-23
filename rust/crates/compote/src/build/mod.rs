//! `compote dev build`: builds the SwiftPM project in the current directory into an iOS app.
//!
//! Port of the Swift implementation's `PackOperation` (swift/Sources/XToolSupport/DevCommand.swift)
//! for SwiftPM projects: reads compote.yml, builds the app and its extensions with the Swift
//! toolchain and the installed Darwin SDK, assembles `compote/<Product>.app` and signs it ad hoc.

pub mod config;
pub mod infoplist;
pub mod sdk;
pub mod swiftpm;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use config::Config;
use infoplist::{BundleKind, InfoInput};
use sdk::DarwinSdk;
use swiftpm::{PackageDescription, SwiftBuild, WrapperTarget};

pub const DEFAULT_TRIPLE: &str = "arm64-apple-ios";

#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub release: bool,
    pub verbose: bool,
    /// Environment from compote.yml, defaulting to its `defaultEnvironment`.
    pub environment: Option<String>,
    pub triple: Option<String>,
    /// Scheme of the Xcode project, before compote.yml's.
    pub scheme: Option<String>,
    pub scripts: Option<crate::xcode::Scripts>,
}

pub struct BuildResult {
    pub app: PathBuf,
    /// For `compote dev` (install and launch), not ported yet.
    #[allow(dead_code)]
    pub bundle_id: String,
}

/// A bundle to assemble: the app or one of its extensions.
struct BundlePlan {
    kind: BundleKind,
    product: swiftpm::LibraryProduct,
    bundle_id: String,
    info_path: Option<String>,
    resources: Vec<String>,
    icon_path: Option<String>,
    entitlements_path: Option<String>,
    extra_info: plist::Dictionary,
}

impl BundlePlan {
    fn target_name(&self) -> String {
        match self.kind {
            BundleKind::App => format!("{}-App", self.product.name),
            BundleKind::Extension => format!("{}-Extension", self.product.name),
        }
    }

    /// The Info.plist compote.yml names.
    fn base_info(&self, root: &Path) -> Result<Option<plist::Dictionary>> {
        match &self.info_path {
            Some(path) => {
                let path = root.join(path);
                Ok(Some(
                    plist::Value::from_file(&path)
                        .with_context(|| format!("Could not read {}", path.display()))?
                        .into_dictionary()
                        .context("Info.plist has invalid format: expected a dictionary.")?,
                ))
            }
            None => Ok(None),
        }
    }
}

/// The project in `directory`: its compote.yml (created when missing) and Package.swift.
pub struct Project {
    pub root: PathBuf,
    pub config: Config,
    pub manifest_dir: PathBuf,
    /// The Xcode workspace or project to build, instead of a Swift package.
    pub xcode: Option<PathBuf>,
}

impl Project {
    pub fn discover(directory: &Path, environment: Option<&str>) -> Result<Self> {
        let root = std::path::absolute(directory)?;
        let config_path = ["compote.yml", "xtool.yml"]
            .iter()
            .map(|n| root.join(n))
            .find(|p| p.is_file());
        let config = match &config_path {
            Some(path) => Config::parse(
                &std::fs::read_to_string(path)
                    .with_context(|| format!("Could not read {}", path.display()))?,
            )?,
            None => Config::parse(Config::DEFAULT_YAML)?,
        };
        let (config, selected) = config.resolving_environment(environment)?;
        if let Some(selected) = selected {
            println!("Environment: {selected}");
        }
        let mut xcode = None;
        let manifest_dir = if let Some(project) = &config.project {
            let path = root.join(project);
            if !path.exists() {
                bail!("compote.yml: Could not find project '{project}'.");
            }
            let extension = path.extension().unwrap_or_default();
            if extension == "xcodeproj" || extension == "xcworkspace" {
                xcode = Some(path.clone());
            } else if path.file_name().and_then(|n| n.to_str()) != Some("Package.swift") {
                bail!(
                    "compote.yml: 'project' must be an .xcworkspace, an .xcodeproj or a Package.swift, not '{project}'."
                );
            }
            path.parent().context("project has no parent")?.to_owned()
        } else {
            xcode = crate::xcode::find(&root)?;
            let is_manifest = |name: &str| {
                name == "Package.swift"
                    || (name.starts_with("Package@") && name.ends_with(".swift"))
            };
            let mut names =
                std::fs::read_dir(&root)?.filter_map(|e| e.ok()?.file_name().into_string().ok());
            if xcode.is_none() && !names.any(|n| is_manifest(&n)) {
                bail!(
                    "Could not find Package.swift, an Xcode workspace, or an Xcode project in this directory."
                );
            }
            root.clone()
        };

        if config_path.is_none() && xcode.is_some() {
            // An Xcode project has its own bundle ID: nothing to ask in compote.yml.
        } else if config_path.is_none() {
            let path = root.join("compote.yml");
            println!(
                "warning: Could not locate configuration file '{}'. Creating a default configuration with 'com.example' organization ID.",
                path.display()
            );
            std::fs::write(&path, Config::DEFAULT_YAML)?;
        }
        Ok(Self {
            root,
            config,
            manifest_dir,
            xcode,
        })
    }

    fn plans(&self, package: &PackageDescription) -> Result<Vec<BundlePlan>> {
        let config = &self.config;
        let id = config
            .id_specifier()
            .context("compote.yml: Must specify either orgID or bundleID")?;
        let app_product = package.library_product(config.product.as_deref())?.clone();
        let app_bundle_id = id.form_bundle_id(&app_product.name);
        let mut plans = vec![BundlePlan {
            kind: BundleKind::App,
            bundle_id: app_bundle_id.clone(),
            product: app_product,
            info_path: config.info_path.clone(),
            resources: config.resources.clone().unwrap_or_default(),
            icon_path: config.icon_path.clone(),
            entitlements_path: config.entitlements_path.clone(),
            extra_info: config.extra_info(),
        }];
        for ext in config.extensions.iter().flatten() {
            let product = package.library_product(Some(&ext.product))?.clone();
            plans.push(BundlePlan {
                kind: BundleKind::Extension,
                bundle_id: ext
                    .bundle_id
                    .clone()
                    .unwrap_or_else(|| format!("{app_bundle_id}.{}", product.name)),
                product,
                info_path: Some(ext.info_path.clone()),
                resources: ext.resources.clone().unwrap_or_default(),
                icon_path: None,
                entitlements_path: ext.entitlements_path.clone(),
                extra_info: plist::Dictionary::new(),
            });
        }
        Ok(plans)
    }
}

pub fn build(directory: &Path, options: &BuildOptions) -> Result<BuildResult> {
    let project = Project::discover(directory, options.environment.as_deref())?;
    let triple = options.triple.as_deref().unwrap_or(DEFAULT_TRIPLE);
    if !triple.contains("-apple-ios") || triple.ends_with("-simulator") {
        bail!(
            "Unsupported triple '{triple}': the Rust implementation builds for iOS devices (arm64-apple-ios)."
        );
    }
    let scheme = options
        .scheme
        .as_deref()
        .or(project.config.scheme.as_deref());
    if let Some(container) = &project.xcode {
        return crate::xcode::build(
            &project.root,
            container,
            &crate::xcode::Options {
                scheme,
                release: options.release,
                verbose: options.verbose,
                scripts: options.scripts,
                triple,
            },
        );
    }
    if scheme.is_some() {
        bail!("Scheme selection requires an Xcode project or workspace.");
    }
    let sdk = DarwinSdk::installed()?;
    let arch = triple.split('-').next().unwrap_or("arm64");

    let swift = crate::toolchain::resolve();
    let package = PackageDescription::load(&swift, &project.manifest_dir)?;
    let plans = project.plans(&package)?;
    let deployment_target = package
        .ios_deployment_target
        .clone()
        .unwrap_or_else(|| swiftpm::DEFAULT_IOS_DEPLOYMENT_TARGET.to_owned());

    // Stable paths keep SwiftPM's incremental state reusable across builds.
    let output_dir = project.root.join("compote");
    let tmp = output_dir.join(".compote-tmp");
    let swift_sdks = sdk.write_swift_sdk(&tmp.join("swift-sdks"), triple, None)?;
    let wrapper_dir = tmp.join("pack");
    let targets: Vec<WrapperTarget> = plans
        .iter()
        .map(|p| WrapperTarget {
            name: p.target_name(),
            product: p.product.name.clone(),
            is_extension: p.kind == BundleKind::Extension,
        })
        .collect();
    let manifest = swiftpm::wrapper_manifest(
        &project.manifest_dir,
        package.ios_deployment_target.as_deref(),
        &targets,
    )?;
    swiftpm::write_wrapper(&wrapper_dir, &manifest, &targets)?;

    let swift_build = SwiftBuild {
        swift: &swift,
        package_dir: &wrapper_dir,
        swift_sdks: &swift_sdks,
        triple,
        release: options.release,
        verbose: options.verbose,
        module_cache: None,
    };
    swift_build.run()?;
    let bin = swift_build.bin_path()?;

    // Assemble in a staging directory, then move the finished app into place.
    let stage = tmp.join("stage");
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;
    let app_plan = &plans[0];
    let app_dir = stage.join(format!("{}.app", app_plan.product.name));
    let mut signing = Vec::new();
    for plan in plans.iter().skip(1) {
        let dir = app_dir
            .join("PlugIns")
            .join(format!("{}.appex", plan.product.name));
        assemble(
            &project,
            &package,
            &sdk,
            plan,
            &dir,
            &bin,
            &deployment_target,
            arch,
        )?;
        signing.push((dir, plan.entitlements_path.clone()));
    }
    assemble(
        &project,
        &package,
        &sdk,
        app_plan,
        &app_dir,
        &bin,
        &deployment_target,
        arch,
    )?;
    signing.push((app_dir.clone(), app_plan.entitlements_path.clone()));
    // Extensions first, then the app that seals them, as Swift Build orders its CodeSign tasks.
    for (dir, entitlements) in &signing {
        let entitlements = entitlements.as_ref().map(|p| project.root.join(p));
        sign_ad_hoc(dir, entitlements.as_deref())?;
    }

    let output = output_dir.join(app_dir.file_name().unwrap());
    if output.exists() {
        std::fs::remove_dir_all(&output)
            .with_context(|| format!("Could not remove {}", output.display()))?;
    }
    std::fs::rename(&app_dir, &output)?;
    Ok(BuildResult {
        app: output,
        bundle_id: app_plan.bundle_id.clone(),
    })
}

/// Writes an Xcode workspace for the Swift package in `directory`; gives its path.
pub fn generate_xcode_project(directory: &Path) -> Result<PathBuf> {
    let project = Project::discover(directory, None)?;
    if project.xcode.is_some() {
        bail!("generate-xcode-project requires a SwiftPM-based project");
    }
    let swift = crate::toolchain::resolve();
    let package = PackageDescription::load(&swift, &project.manifest_dir)?;
    let mut bundles = Vec::new();
    for plan in project.plans(&package)? {
        let mut info = plan.base_info(&project.root)?.unwrap_or_default();
        for (key, value) in plan.extra_info {
            info.insert(key, value);
        }
        let icon = plan.icon_path.as_deref().map(Path::new);
        if let Some(stem) = icon.and_then(Path::file_stem).and_then(|s| s.to_str()) {
            info.insert("CFBundleIconFile".into(), stem.into());
        }
        bundles.push(crate::xcode::generate::Bundle {
            product: plan.product.name,
            bundle_id: plan.bundle_id,
            is_extension: plan.kind == BundleKind::Extension,
            info,
            resources: plan.resources.into_iter().chain(plan.icon_path).collect(),
            entitlements: plan.entitlements_path,
        });
    }
    let deployment_target = package
        .ios_deployment_target
        .as_deref()
        .unwrap_or(swiftpm::DEFAULT_IOS_DEPLOYMENT_TARGET);
    crate::xcode::generate::write(&project.root, deployment_target, &bundles)
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    project: &Project,
    package: &PackageDescription,
    sdk: &DarwinSdk,
    plan: &BundlePlan,
    dir: &Path,
    bin: &Path,
    deployment_target: &str,
    arch: &str,
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let base = plan.base_info(&project.root)?;
    let icon_file = plan
        .icon_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str());
    let info = infoplist::generate(
        InfoInput {
            kind: plan.kind,
            product: &plan.product.name,
            bundle_id: &plan.bundle_id,
            base,
            extra: plan.extra_info.clone(),
            icon_file,
            deployment_target,
            arch,
        },
        sdk,
    )?;

    // Executable.
    let built = bin.join(plan.target_name());
    let executable = dir.join(&info.executable);
    std::fs::copy(&built, &executable)
        .with_context(|| format!("Could not copy {}", built.display()))?;
    set_executable(&executable)?;

    // Info.plist, in Swift Build's output format for iOS, and PkgInfo for apps.
    plist::Value::Dictionary(info.plist.clone()).to_file_binary(dir.join("Info.plist"))?;
    if plan.kind == BundleKind::App {
        std::fs::write(dir.join("PkgInfo"), infoplist::pkg_info(&info.plist))?;
    }

    // compote.yml resources and icon, copied verbatim (directories included).
    let mut copied = Vec::new();
    for path in plan.resources.iter().chain(plan.icon_path.iter()) {
        let source = std::path::absolute(project.root.join(path))?;
        if copied.contains(&source) {
            continue;
        }
        let name = source
            .file_name()
            .with_context(|| format!("Invalid resource path '{path}'"))?;
        copy_recursively(&source, &dir.join(name))
            .with_context(|| format!("Could not copy resource '{path}'"))?;
        copied.push(source);
    }

    // SwiftPM resource bundles of the targets this bundle links.
    for bundle in package.resource_bundles(&plan.product) {
        let source = bin.join(&bundle);
        if source.is_dir() {
            copy_recursively(&source, &dir.join(&bundle))?;
        }
    }
    Ok(())
}

pub fn copy_recursively(source: &Path, destination: &Path) -> Result<()> {
    if source.is_dir() {
        std::fs::create_dir_all(destination)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_recursively(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(source, destination)?;
    }
    Ok(())
}

#[cfg(unix)]
pub fn set_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
pub fn set_executable(_path: &Path) -> Result<()> {
    Ok(())
}

/// Signs `bundle` ad hoc, shallowly, as the Swift implementation's codesign emulator does
/// (`CodesignTool` with `RCodesignSigner`): an empty entitlements dictionary unless the bundle
/// declares an entitlements file.
pub fn sign_ad_hoc(bundle: &Path, entitlements: Option<&Path>) -> Result<()> {
    use apple_codesign::{SettingsScope, SigningSettings, UnifiedSigner};

    let entitlements = match entitlements {
        Some(path) => plist::Value::from_file(path)
            .with_context(|| format!("Could not read {}", path.display()))?,
        None => plist::Value::Dictionary(plist::Dictionary::new()),
    };
    if entitlements.as_dictionary().is_none() {
        bail!("Entitlements must be a property list dictionary");
    }
    let mut xml = Vec::new();
    entitlements.to_writer_xml(&mut xml)?;

    let mut settings = SigningSettings::default();
    settings.set_shallow(true);
    settings
        .set_entitlements_xml(SettingsScope::Main, String::from_utf8(xml)?)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    with_signing_permissions(bundle, || {
        UnifiedSigner::new(settings)
            .sign_path_in_place(bundle)
            .map_err(|e| anyhow::anyhow!("Could not sign {}: {e}", bundle.display()))
    })
}

/// Runs `body` with every file of `dir` made 0644, then restores their permissions, as
/// `RCodesignSigner` does around signing.
#[cfg(unix)]
fn with_signing_permissions(dir: &Path, body: impl FnOnce() -> Result<()>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fn files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                files(&entry.path(), out)?;
            } else if kind.is_file() {
                out.push(entry.path());
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    files(dir, &mut paths)?;
    let mut original = Vec::new();
    for path in paths {
        let mode = std::fs::metadata(&path)?.permissions().mode() & 0o7777;
        if mode != 0o644 {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
            original.push((path, mode));
        }
    }
    let result = body();
    for (path, mode) in original {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
    }
    result
}

#[cfg(not(unix))]
fn with_signing_permissions(_dir: &Path, body: impl FnOnce() -> Result<()>) -> Result<()> {
    body()
}
