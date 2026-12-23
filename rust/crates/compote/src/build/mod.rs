//! `compote dev build`: builds the SwiftPM project in the current directory into an iOS app.
//!
//! Port of the Swift implementation's `PackOperation` (swift/Sources/XToolSupport/DevCommand.swift)
//! for SwiftPM projects: reads compote.yml, builds the app and its extensions with the Swift
//! toolchain and the installed Darwin SDK, assembles `compote/<Product>.app` and signs it ad hoc.

pub mod assets;
pub mod config;
pub mod guard;
pub mod infoplist;
pub mod sdk;
pub mod shaders;
pub mod swiftpm;
mod watch;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use assets::Catalog;
use config::Config;
pub use guard::copy_recursively;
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
    /// The app is then signed with the Apple ID, for a device.
    pub signed: bool,
}

pub struct BuildResult {
    pub app: PathBuf,
    /// For `compote dev` (install and launch), not ported yet.
    #[allow(dead_code)]
    pub bundle_id: String,
}

/// A bundle to assemble: the app, one of its extensions or its watch app.
struct BundlePlan {
    kind: BundleKind,
    product: swiftpm::LibraryProduct,
    /// The container of a watch-only app: nothing of the package is in it.
    is_stub: bool,
    bundle_id: String,
    info_path: Option<String>,
    resources: Vec<String>,
    icon_path: Option<String>,
    entitlements_path: Option<String>,
    extra_info: plist::Dictionary,
    /// Info.plist keys of compote's, which the project's win over.
    generated_info: plist::Dictionary,
    /// The executable, when it is not the one SwiftPM leaves for the target.
    executable: Option<PathBuf>,
}

impl BundlePlan {
    fn target_name(&self) -> String {
        match self.kind {
            BundleKind::App => format!("{}-App", self.product.name),
            BundleKind::Extension => format!("{}-Extension", self.product.name),
            BundleKind::Watch => format!("{}-Watch", self.product.name),
        }
    }

    fn wrapper_target(&self) -> WrapperTarget {
        WrapperTarget {
            name: self.target_name(),
            product: (!self.is_stub).then(|| self.product.name.clone()),
            is_extension: self.kind == BundleKind::Extension,
        }
    }

    /// The catalogs of the bundle itself: those of compote.yml's resources and, for an app, the
    /// icons and the accent color of its packages, which iOS looks for in the app only.
    fn catalogs(&self, root: &Path, bin: &Path, bundles: &[String]) -> Result<Vec<Catalog>> {
        let mut out = Vec::new();
        for path in &self.resources {
            let path = std::path::absolute(root.join(path))?;
            if is_catalog(&path) {
                if self.kind == BundleKind::Watch {
                    return Err(watch::no_catalog(&path));
                }
                out.push(Catalog::load(&path)?);
            }
        }
        if self.kind == BundleKind::Extension {
            for catalog in &mut out {
                catalog.icons.clear();
            }
            return Ok(out);
        }
        for bundle in bundles {
            guard::plain_name("A resource bundle of the package", bundle)?;
            let directory = bin.join(bundle);
            if !directory.is_dir() {
                continue;
            }
            for path in catalogs_in(&directory)? {
                if self.kind == BundleKind::Watch {
                    return Err(watch::no_catalog(&path));
                }
                let mut catalog = Catalog::load(&path)?;
                catalog.images.clear();
                let has_icons = out.iter().any(|c: &Catalog| !c.icons.is_empty());
                let has_accent = assets::has_color(&out, ACCENT_COLOR);
                if has_icons {
                    catalog.icons.clear();
                }
                catalog
                    .colors
                    .retain(|c| !has_accent && c.name == ACCENT_COLOR);
                out.push(catalog);
            }
        }
        Ok(out)
    }

    /// The app icon to show: the one Info.plist names, `AppIcon`, or the only one.
    /// `iconPath` in compote.yml comes before any.
    fn catalog_icon(
        &self,
        info: Option<&plist::Dictionary>,
        catalogs: &[Catalog],
    ) -> Option<String> {
        let names = assets::icon_names(catalogs);
        if self.icon_path.is_some() || names.is_empty() {
            return None;
        }
        let named = self
            .extra_info
            .get("CFBundleIconName")
            .or_else(|| info?.get("CFBundleIconName"))
            .and_then(plist::Value::as_string);
        if let Some(name) = named {
            return Some(name.to_owned());
        }
        match names.as_slice() {
            [only] => Some(only.clone()),
            _ => Some("AppIcon".to_owned()),
        }
    }

    /// The shaders compote.yml lists in the bundle's resources: its own library.
    fn own_shaders(&self, root: &Path) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for path in &self.resources {
            let path = std::path::absolute(root.join(path))?;
            if is_shader(&path) && !out.contains(&path) {
                out.push(path);
            }
        }
        Ok(out)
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
        let watch_only = config.watch.as_ref().filter(|w| w.watch_only);
        let app_product = match watch_only {
            Some(watch) => watch::container(config.product.as_deref().unwrap_or(&watch.product)),
            None => package.library_product(config.product.as_deref())?.clone(),
        };
        let app_bundle_id = id.form_bundle_id(&app_product.name);
        let mut plans = vec![BundlePlan {
            kind: BundleKind::App,
            is_stub: watch_only.is_some(),
            bundle_id: app_bundle_id.clone(),
            product: app_product,
            info_path: config.info_path.clone(),
            resources: config.resources.clone().unwrap_or_default(),
            icon_path: config.icon_path.clone(),
            entitlements_path: config.entitlements_path.clone(),
            extra_info: config.extra_info(),
            generated_info: match watch_only {
                Some(_) => watch::container_info(),
                None => plist::Dictionary::new(),
            },
            executable: None,
        }];
        for ext in config.extensions.iter().flatten() {
            let product = package.library_product(Some(&ext.product))?.clone();
            plans.push(BundlePlan {
                kind: BundleKind::Extension,
                is_stub: false,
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
                generated_info: plist::Dictionary::new(),
                executable: None,
            });
        }
        if let Some(watch) = &config.watch {
            let plan = watch::plan(self, watch, &plans[0], package)?;
            plans.push(plan);
        }
        // Each becomes a file name in the app, and the app's is removed before a build.
        for plan in &plans {
            guard::plain_name("A product of the package", &plan.product.name)?;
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
    if options.signed && project.config.watch.is_some() {
        bail!(
            "compote can't sign Apple Watch apps yet: `compote dev build` builds this project, without --sign."
        );
    }
    let sdk = DarwinSdk::installed()?;
    let arch = triple.split('-').next().unwrap_or("arm64");

    let swift = crate::toolchain::resolve();
    let package = PackageDescription::load(&swift, &project.manifest_dir)?;
    let mut plans = project.plans(&package)?;
    let deployment_target = package
        .ios_deployment_target
        .clone()
        // A watch-only package has no iOS version to declare.
        .or_else(|| {
            sdk.minimum_deployment_target
                .clone()
                .filter(|_| plans[0].is_stub)
        })
        .unwrap_or_else(|| swiftpm::DEFAULT_IOS_DEPLOYMENT_TARGET.to_owned());
    let watch_plan = plans.pop_if(|plan| plan.kind == BundleKind::Watch);
    let watch_build = match (&watch_plan, &project.config.watch) {
        (Some(plan), Some(config)) => Some(watch::Build::prepare(
            &project, config, plan, &package, &sdk,
        )?),
        _ => None,
    };

    // Before SwiftPM's build, which takes minutes, when they can't be compiled.
    let mut shaders = Vec::new();
    for plan in &plans {
        shaders.extend(plan.own_shaders(&project.root)?);
        let of_targets = shaders::of_product(&project.manifest_dir, &package, &plan.product)?;
        shaders.extend(of_targets.into_iter().flat_map(|b| b.sources));
    }
    let metal = match shaders.first() {
        Some(first) => Some(crate::metal::required(
            &first.file_name().unwrap_or_default().to_string_lossy(),
        )?),
        None => None,
    };

    // Stable paths keep SwiftPM's incremental state reusable across builds.
    let output_dir = project.root.join("compote");
    let tmp = output_dir.join(".compote-tmp");
    let stage = tmp.join("stage");
    for name in ["stage", "swift-sdks", "pack", "metal", watch::DIRECTORY] {
        let swiftpm = tmp.join(name).join(".build");
        guard::output(&project.root, &tmp.join(name), Some(&swiftpm))?;
    }
    let swift_sdks = sdk.write_swift_sdk(&tmp.join("swift-sdks"), triple, None)?;
    let wrapper_dir = tmp.join("pack");
    let targets: Vec<WrapperTarget> = plans.iter().map(BundlePlan::wrapper_target).collect();
    let ios = match plans[0].is_stub {
        true => Some(deployment_target.as_str()),
        false => package.ios_deployment_target.as_deref(),
    };
    let manifest = swiftpm::wrapper_manifest(
        &project.manifest_dir,
        ios.map(|version| ("iOS", version)),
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
    let watch_bin = match (&watch_build, watch_plan) {
        (Some(build), Some(mut plan)) => {
            let bin = build.run(&swift, &project, &mut plan, &tmp, &swift_sdks, options)?;
            Some((plan, bin))
        }
        _ => None,
    };

    // Assemble in a staging directory, then move the finished app into place.
    guard::remove_directory(&tmp, &stage)?;
    std::fs::create_dir_all(&stage)?;
    let metal_dir = tmp.join("metal");
    std::fs::create_dir_all(&metal_dir)?;
    let shaders = metal.as_ref().map(|metal| shaders::Compiler {
        metal,
        sdk: &sdk.sdk_dir,
        deployment_target: &deployment_target,
        directory: &metal_dir,
        root: &project.root,
    });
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
            shaders.as_ref(),
        )?;
        signing.push((dir, plan.entitlements_path.clone()));
    }
    if let (Some((plan, bin)), Some(build)) = (&watch_bin, &watch_build) {
        let dir = watch::directory(&app_dir, &plan.product.name);
        assemble(
            &project,
            &package,
            &build.sdk,
            plan,
            &dir,
            bin,
            &build.deployment_target,
            "",
            None,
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
        shaders.as_ref(),
    )?;
    signing.push((app_dir.clone(), app_plan.entitlements_path.clone()));
    // Extensions and the watch app first, then the app that seals them, as Swift Build orders its CodeSign tasks.
    for (dir, entitlements) in &signing {
        let entitlements = entitlements.as_ref().map(|p| project.root.join(p));
        sign_ad_hoc(dir, entitlements.as_deref())?;
    }

    let output = output_dir.join(app_dir.file_name().unwrap());
    guard::remove_directory(&output_dir, &output)?;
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
    if project.config.watch.is_some() {
        bail!(
            "generate-xcode-project does not write Apple Watch apps yet (`watch` in compote.yml)"
        );
    }
    let swift = crate::toolchain::resolve();
    let package = PackageDescription::load(&swift, &project.manifest_dir)?;
    let mut bundles = Vec::new();
    for plan in project.plans(&package)? {
        let base = plan.base_info(&project.root)?;
        // Those of the packages are known once built only.
        let catalogs = plan.catalogs(&project.root, Path::new(""), &[])?;
        let app_icon = plan.catalog_icon(base.as_ref(), &catalogs);
        let accent_color =
            assets::has_color(&catalogs, ACCENT_COLOR).then(|| ACCENT_COLOR.to_owned());
        let mut info = base.unwrap_or_default();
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
            app_icon,
            accent_color,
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
    shaders: Option<&shaders::Compiler>,
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let base = plan.base_info(&project.root)?;
    let icon_file = plan
        .icon_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str());
    let bundles: Vec<String> = package.resource_bundles(&plan.product);
    let catalogs = plan.catalogs(&project.root, bin, &bundles)?;
    let compiled = assets::compile(
        &catalogs,
        &assets::Options {
            deployment_target,
            icon: plan.catalog_icon(base.as_ref(), &catalogs).as_deref(),
            // Without a build setting to choose them, all the others.
            alternate_icons: match plan.icon_path {
                None => assets::icon_names(&catalogs),
                Some(_) => Vec::new(),
            },
            colors: assets::has_color(&catalogs, ACCENT_COLOR)
                .then(|| ("NSAccentColorName", ACCENT_COLOR.to_owned()))
                .into_iter()
                .collect(),
        },
    )?;
    let mut info = infoplist::generate(
        InfoInput {
            kind: plan.kind,
            product: &plan.product.name,
            bundle_id: &plan.bundle_id,
            base,
            extra: plan.extra_info.clone(),
            generated: plan.generated_info.clone(),
            icon_file,
            deployment_target,
            arch,
        },
        sdk,
    )?;

    compiled.merge_info(&mut info.plist);

    // Executable.
    let built = plan
        .executable
        .clone()
        .unwrap_or_else(|| bin.join(plan.target_name()));
    guard::plain_name("CFBundleExecutable", &info.executable)?;
    let executable = dir.join(&info.executable);
    std::fs::copy(&built, &executable)
        .with_context(|| format!("Could not copy {}", built.display()))?;
    set_executable(&executable)?;

    // Info.plist, in Swift Build's output format for iOS, and PkgInfo for apps.
    plist::Value::Dictionary(info.plist.clone()).to_file_binary(dir.join("Info.plist"))?;
    if plan.kind != BundleKind::Extension {
        std::fs::write(dir.join("PkgInfo"), infoplist::pkg_info(&info.plist))?;
    }

    compiled.write(dir)?;

    // compote.yml resources and icon, copied verbatim (directories included).
    let mut copied = Vec::new();
    for path in plan.resources.iter().chain(plan.icon_path.iter()) {
        let source = std::path::absolute(project.root.join(path))?;
        if copied.contains(&source) || is_catalog(&source) || is_shader(&source) {
            continue;
        }
        let name = source
            .file_name()
            .with_context(|| format!("Invalid resource path '{path}'"))?;
        copy_recursively(&source, &dir.join(name))
            .with_context(|| format!("Could not copy resource '{path}'"))?;
        copied.push(source);
    }

    let own = plan.own_shaders(&project.root)?;
    if let Some(shaders) = shaders.filter(|_| !own.is_empty()) {
        shaders.compile_into(dir, dir, &plan.target_name(), &own)?;
    }

    // SwiftPM resource bundles of the targets this bundle links.
    let of_targets = shaders::of_product(&project.manifest_dir, package, &plan.product)?;
    for bundle in bundles {
        guard::plain_name("A resource bundle of the package", &bundle)?;
        let source = bin.join(&bundle);
        if source.is_dir() {
            let to = dir.join(&bundle);
            copy_resource_bundle(&source, &to, deployment_target)?;
            if let Some(shaders) = shaders
                && let Some(found) = of_targets.iter().find(|b| b.bundle == bundle)
            {
                shaders.compile_into(&source, &to, &bundle, &found.sources)?;
                identify_bundle(&to)?;
            }
        }
    }
    Ok(())
}

/// The color set Xcode's templates have for the color of an app's controls.
const ACCENT_COLOR: &str = "AccentColor";

pub(crate) fn is_catalog(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "xcassets") && path.is_dir()
}

fn is_shader(path: &Path) -> bool {
    crate::metal::compile::is_source(path)
}

/// The asset catalogs at the top of a directory.
fn catalogs_in(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        out.push(entry?.path());
    }
    out.retain(|p| is_catalog(p));
    out.sort();
    Ok(out)
}

/// Copies the resource bundle of a package target, and compiles the asset catalogs in it:
/// outside of macOS, SwiftPM copies them as they are.
pub fn copy_resource_bundle(source: &Path, to: &Path, deployment_target: &str) -> Result<()> {
    copy_recursively(source, to)?;
    let paths = catalogs_in(to)?;
    if paths.is_empty() {
        return Ok(());
    }
    let catalogs = catalogs_in(source)?
        .iter()
        .map(|p| Catalog::load(p))
        .collect::<Result<Vec<_>>>()?;
    assets::compile(
        &catalogs,
        &assets::Options {
            deployment_target,
            icon: None,
            alternate_icons: Vec::new(),
            colors: Vec::new(),
        },
    )?
    .write(to)?;
    for path in paths {
        guard::remove_directory(to, &path)?;
    }
    identify_bundle(to)
}

/// Gives a resource bundle whose content was compiled an identity, as Xcode gives every one.
///
/// SwiftPM writes an Info.plist with the language alone when the package has a default
/// localization. Without an identifier, iOS finds nothing in the bundle's Assets.car: what is
/// missing is added, and what is there stays.
pub fn identify_bundle(to: &Path) -> Result<()> {
    let info = to.join("Info.plist");
    let mut plist = if info.exists() {
        plist::Value::from_file(&info)
            .with_context(|| format!("Could not read {}", info.display()))?
            .into_dictionary()
            .with_context(|| format!("{} is not a dictionary", info.display()))?
    } else {
        plist::Dictionary::new()
    };
    let name = to.file_stem().unwrap_or_default().to_string_lossy();
    let identifier: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let mut changed = false;
    for (key, value) in [
        ("CFBundleIdentifier", format!("{identifier}.resources")),
        ("CFBundleInfoDictionaryVersion", "6.0".to_owned()),
        ("CFBundleName", name.clone().into_owned()),
        ("CFBundlePackageType", "BNDL".to_owned()),
        ("CFBundleShortVersionString", "1.0".to_owned()),
        ("CFBundleVersion", "1".to_owned()),
    ] {
        if !plist.contains_key(key) {
            plist.insert(key.into(), value.into());
            changed = true;
        }
    }
    if changed {
        plist::Value::Dictionary(plist).to_file_binary(&info)?;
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

#[cfg(test)]
mod hostile_tests {
    use super::*;

    fn description(package: &str, product: &str) -> PackageDescription {
        let json = serde_json::json!({
            "name": package,
            "products": [{"name": product, "targets": ["T"], "type": {"library": ["automatic"]}}],
            "targets": [{"name": "T", "type": "regular", "dependencies": [],
                         "resources": [{"path": "r", "rule": {"copy": {}}}]}],
        });
        PackageDescription::parse(json.to_string().as_bytes()).unwrap()
    }

    fn project(root: &Path, info: &str) -> Project {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("Package.swift"), "").unwrap();
        std::fs::write(
            root.join("compote.yml"),
            format!("version: 1\nbundleID: com.example.app\n{info}"),
        )
        .unwrap();
        Project::discover(root, None).unwrap()
    }

    #[test]
    fn product_names_of_a_package_are_plain() {
        let dir = tempfile::tempdir().unwrap();
        let project = project(dir.path(), "");
        for name in ["../../victim", "C:x", "a\\b", "..", "nul"] {
            let error = match project.plans(&description("P", name)) {
                Ok(_) => panic!("{name} should have been refused"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains(name), "{error}");
        }
    }

    /// Assembles an app in `dir/a/b/App.app`; gives what appeared in `dir/a` beside `b`.
    fn assembled(package: &str, info: &str) -> (Result<()>, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let sdk = sdk::tests::fake_sdk(&dir.path().join("sdk"));
        let project = project(&dir.path().join("project"), info);
        let description = description(package, "App");
        let bin = dir.path().join("x/y/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("App-App"), "binary").unwrap();
        let bundle = bin.join(format!("{package}_T.bundle"));
        std::fs::create_dir_all(bundle).unwrap();
        let app = dir.path().join("a/b/App.app");
        let result = project.plans(&description).and_then(|plans| {
            assemble(
                &project,
                &description,
                &sdk,
                &plans[0],
                &app,
                &bin,
                "17.0",
                "arm64",
                None,
            )
        });
        let escaped = std::fs::read_dir(dir.path().join("a"))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "b")
            .collect();
        (result, escaped)
    }

    /// The catalogs of compote.yml go to the app, those of a target to its resource bundle, and
    /// the icon to the app wherever it is.
    #[test]
    fn catalogs_of_a_package_are_compiled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let color = r#"{"colors":[{"color":{"components":{"red":"1","green":"1","blue":"1"}}}]}"#;
        let set = |path: &str, contents: &str| {
            std::fs::create_dir_all(root.join(path)).unwrap();
            std::fs::write(root.join(path).join("Contents.json"), contents).unwrap();
        };
        set("project/App.xcassets/Brand.colorset", color);
        set("bin/P_T.bundle/A.xcassets/AccentColor.colorset", color);
        set("bin/P_T.bundle/A.xcassets/Jar.colorset", color);
        let icon = "bin/P_T.bundle/A.xcassets/Face.appiconset";
        set(
            icon,
            r#"{"images":[{"filename":"i.png","size":"1024x1024"}]}"#,
        );
        let mut png = Vec::new();
        let mut writer = png::Encoder::new(&mut png, 2, 2).write_header().unwrap();
        writer.write_image_data(&[9; 4]).unwrap();
        writer.finish().unwrap();
        std::fs::write(root.join(icon).join("i.png"), &png).unwrap();
        std::fs::write(root.join("bin/App-App"), "binary").unwrap();

        let sdk = sdk::tests::fake_sdk(&root.join("sdk"));
        let build = |name: &str, info: &str| {
            let project = project(
                &root.join("project"),
                &format!("resources: [App.xcassets]\n{info}"),
            );
            let package = description("P", "App");
            let plans = project.plans(&package).unwrap();
            let app = root.join(name);
            let bin = root.join("bin");
            assemble(
                &project, &package, &sdk, &plans[0], &app, &bin, "17.0", "arm64", None,
            )
            .unwrap();
            let info = plist::Value::from_file(app.join("Info.plist")).unwrap();
            (app, info.into_dictionary().unwrap())
        };
        let (app, info) = build("App.app", "");
        assert_eq!(info["CFBundleIconName"].as_string(), Some("Face"));
        assert_eq!(info["NSAccentColorName"].as_string(), Some("AccentColor"));
        assert!(!app.join("App.xcassets").exists());
        assert!(!app.join("P_T.bundle/A.xcassets").exists());
        assert!(app.join("Face60x60@3x.png").is_file());
        assert!(app.join("P_T.bundle/Info.plist").is_file());
        let holds = |path: &str, name: &str| {
            let data = std::fs::read(app.join(path)).unwrap();
            data.windows(name.len()).any(|w| w == name.as_bytes())
        };
        assert!(holds("Assets.car", "Brand") && holds("Assets.car", "Face"));
        assert!(!holds("Assets.car", "Jar"));
        assert!(holds("P_T.bundle/Assets.car", "Jar"));

        // compote.yml's own icon wins.
        std::fs::write(root.join("project/mine.png"), png).unwrap();
        let (app, info) = build("Other.app", "iconPath: mine.png\n");
        assert_eq!(info["CFBundleIconFile"].as_string(), Some("mine"));
        assert!(!info.contains_key("CFBundleIconName") && !info.contains_key("CFBundleIcons"));
        assert!(!app.join("Face60x60@3x.png").exists());
    }

    /// A target's shaders go to the library of its resource bundle, compote.yml's to the app's.
    #[test]
    fn shaders_of_a_package_are_compiled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |path: &str, text: &str| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        };
        write("project/App.metal", "app");
        write("project/Sources/T/Wave.metal", "#include \"Wave.h\"");
        write("project/Sources/T/Wave.h", "");
        write("project/Sources/T/raw/Raw.metal", "raw");
        // As SwiftPM leaves the bundle.
        write("bin/P_T.bundle/Wave.metal", "wave");
        write("bin/P_T.bundle/raw/Raw.metal", "raw");
        write("bin/App-App", "binary");
        let package = |resources: serde_json::Value| {
            let json = serde_json::json!({
                "name": "P",
                "products": [{"name": "App", "targets": ["T"], "type": {"library": ["automatic"]}}],
                "targets": [{"name": "T", "type": "regular", "dependencies": [], "resources": resources}],
            });
            PackageDescription::parse(json.to_string().as_bytes()).unwrap()
        };
        let declared = package(serde_json::json!([
            {"path": "Wave.metal", "rule": {"process": {}}}, {"path": "raw", "rule": {"copy": {}}}
        ]));
        let sdk = sdk::tests::fake_sdk(&root.join("sdk"));
        let project = project(&root.join("project"), "resources: [App.metal]\n");
        let metal = crate::metal::tests::fake(&root.join("tool"));
        let directory = root.join("compiled");
        std::fs::create_dir_all(&directory).unwrap();
        let compiler = shaders::Compiler {
            metal: &metal,
            sdk: &sdk.sdk_dir,
            deployment_target: "17.0",
            directory: &directory,
            root,
        };
        let plans = project.plans(&declared).unwrap();
        let (app, bin) = (root.join("App.app"), root.join("bin"));
        assemble(
            &project,
            &declared,
            &sdk,
            &plans[0],
            &app,
            &bin,
            "17.0",
            "arm64",
            Some(&compiler),
        )
        .unwrap();
        let read = |path: &str| std::fs::read_to_string(app.join(path)).unwrap();
        assert_eq!(read("default.metallib"), "LIBAIR(app)");
        assert!(read("P_T.bundle/default.metallib").contains("Wave.h"));
        assert!(!app.join("App.metal").exists() && !app.join("P_T.bundle/Wave.metal").exists());
        assert_eq!(read("P_T.bundle/raw/Raw.metal"), "raw");
        assert!(app.join("P_T.bundle/Info.plist").is_file());

        // A framework of the app may bring the same bundle again.
        let (from, to) = (bin.join("P_T.bundle"), app.join("P_T.bundle"));
        let sources = [root.join("project/Sources/T/Wave.metal")];
        copy_resource_bundle(&from, &to, "17.0").unwrap();
        compiler
            .compile_into(&from, &to, "P_T.bundle", &sources)
            .unwrap();
        assert!(!to.join("Wave.metal").exists());
        // But one that was in the package is not written over.
        write("bin/P_T.bundle/default.metallib", "theirs");
        assert!(
            compiler
                .compile_into(&from, &to, "P_T.bundle", &sources)
                .is_err()
        );

        // Without resources SwiftPM would leave the shaders out without a word.
        let undeclared = package(serde_json::json!([]));
        let error = shaders::of_product(&project.root, &undeclared, &plans[0].product)
            .unwrap_err()
            .to_string();
        assert!(error.contains("resources: [.process("), "{error}");
    }

    /// SwiftPM's Info.plist has the language alone when the package has a default localization:
    /// iOS found no image nor color in such a bundle.
    #[test]
    fn a_resource_bundle_keeps_its_info_and_gets_an_identifier() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("My_App.bundle");
        std::fs::create_dir(&bundle).unwrap();
        let info = bundle.join("Info.plist");
        let read = || {
            plist::Value::from_file(&info)
                .unwrap()
                .into_dictionary()
                .unwrap()
        };

        let mut swiftpm = plist::Dictionary::new();
        swiftpm.insert("CFBundleDevelopmentRegion".into(), "fr".into());
        swiftpm.insert("CFBundleVersion".into(), "7".into());
        plist::Value::Dictionary(swiftpm)
            .to_file_xml(&info)
            .unwrap();
        identify_bundle(&bundle).unwrap();
        let of = |key: &str| read()[key].as_string().unwrap().to_owned();
        assert_eq!(of("CFBundleDevelopmentRegion"), "fr");
        assert_eq!(of("CFBundleVersion"), "7");
        assert_eq!(of("CFBundleIdentifier"), "My-App.resources");
        assert_eq!(of("CFBundlePackageType"), "BNDL");

        std::fs::remove_file(&info).unwrap();
        identify_bundle(&bundle).unwrap();
        assert_eq!(of("CFBundleIdentifier"), "My-App.resources");
    }

    #[test]
    fn an_app_of_a_package_is_written_in_its_bundle_only() {
        assembled("P", "").0.unwrap();
        for (package, info) in [
            ("../../P", ""),
            ("P", "info:\n  CFBundleExecutable: ../../escaped\n"),
        ] {
            let (result, escaped) = assembled(package, info);
            assert!(escaped.is_empty(), "written outside: {escaped:?}");
            assert!(result.is_err(), "{package} {info} should have been refused");
        }
    }
}
