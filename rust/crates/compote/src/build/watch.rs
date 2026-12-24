//! The Apple Watch app of a project, `watch` in compote.yml (SPEC-246b): a single-target app in
//! the `Watch` directory of the iOS app, built for the two architectures of watches. A watch-only
//! app goes in an iOS app that does nothing (ADR-bcee).

use std::path::{Path, PathBuf};

use anyhow::{Context, Error, Result, anyhow, bail};
use plist::{Dictionary, Value};

use super::config::Watch;
use super::infoplist::{self, BundleKind};
use super::sdk::{DarwinSdk, WATCH_TRIPLES};
use super::swiftpm::{self, LibraryProduct, PackageDescription, SwiftBuild};
use super::{BuildOptions, BundlePlan, Project, is_catalog, shaders};
use crate::doctor::version_is_newer;
use crate::toolchain::Swift;

/// The wrapper package of the watch app, in the build directory.
pub const DIRECTORY: &str = "pack-watch";

/// Where the iOS app `app` carries the watch app.
pub fn directory(app: &Path, product: &str) -> PathBuf {
    app.join("Watch").join(format!("{product}.app"))
}

/// The product of the iOS container of a watch-only app: a name alone.
pub fn container(name: &str) -> LibraryProduct {
    LibraryProduct {
        name: name.to_owned(),
        kind: "automatic".into(),
        targets: Vec::new(),
    }
}

/// What Xcode adds to the Info.plist of such a container (`watchapp2-container` in Swift
/// Build's DarwinProductTypes.xcspec).
pub fn container_info() -> Dictionary {
    let mut info = Dictionary::new();
    info.insert("ITSWatchOnlyContainer".into(), true.into());
    info.insert("LSApplicationLaunchProhibited".into(), true.into());
    info
}

pub fn no_catalog(path: &Path) -> Error {
    anyhow!(
        "{} can't go in the watch app: compote only compiles asset catalogs for iOS.",
        path.display()
    )
}

/// The bundle ID the finished Info.plist will have: the project's own comes first.
fn final_bundle_id(plan: &BundlePlan, root: &Path) -> Result<String> {
    let mut info = plan.base_info(root)?.unwrap_or_default();
    info.extend(plan.extra_info.clone());
    Ok(infoplist::plist_setting(
        &info,
        "CFBundleIdentifier",
        "PRODUCT_BUNDLE_IDENTIFIER",
        &plan.bundle_id,
    ))
}

pub fn plan(
    project: &Project,
    watch: &Watch,
    app: &BundlePlan,
    package: &PackageDescription,
) -> Result<BundlePlan> {
    let app_id = final_bundle_id(app, &project.root)?;
    let mut extra_info = Dictionary::new();
    let name = watch.display_name.as_ref();
    if let Some(name) = name.or(project.config.display_name.as_ref()) {
        extra_info.insert("CFBundleDisplayName".into(), Value::String(name.clone()));
    }
    let mut generated_info = Dictionary::new();
    generated_info.insert("WKApplication".into(), true.into());
    // One or the other: a watch-only app has no companion.
    if watch.watch_only {
        generated_info.insert("WKWatchOnly".into(), true.into());
    } else {
        generated_info.insert(
            "WKCompanionAppBundleIdentifier".into(),
            Value::String(app_id.clone()),
        );
    }
    let plan = BundlePlan {
        kind: BundleKind::Watch,
        product: package.library_product(Some(&watch.product))?.clone(),
        is_stub: false,
        bundle_id: watch
            .bundle_id
            .clone()
            .unwrap_or_else(|| format!("{app_id}.watchkitapp")),
        info_path: watch.info_path.clone(),
        resources: watch.resources.clone().unwrap_or_default(),
        icon_path: None,
        entitlements_path: watch.entitlements_path.clone(),
        extra_info,
        generated_info,
        executable: None,
    };
    let id = final_bundle_id(&plan, &project.root)?;
    let own = id.strip_prefix(&app_id).and_then(|r| r.strip_prefix('.'));
    if own.is_none_or(str::is_empty) {
        bail!(
            "compote.yml: watch.bundleID must start with the app's bundle ID followed by a dot, '{app_id}.'. Got '{id}'."
        );
    }
    Ok(plan)
}

/// The build of a watch app, once what would stop it was looked for.
pub struct Build {
    pub sdk: DarwinSdk,
    pub deployment_target: String,
}

impl Build {
    pub fn prepare(
        project: &Project,
        watch: &Watch,
        plan: &BundlePlan,
        package: &PackageDescription,
        sdk: &DarwinSdk,
    ) -> Result<Self> {
        let sdk = sdk.required_watch()?;
        let deployment_target = deployment_target(watch, package, &sdk)?;
        for path in &plan.resources {
            let path = std::path::absolute(project.root.join(path))?;
            if is_catalog(&path) {
                return Err(no_catalog(&path));
            }
        }
        let mut metal = plan.own_shaders(&project.root)?;
        for bundle in shaders::of_product(&project.manifest_dir, package, &plan.product)? {
            metal.extend(bundle.sources);
        }
        if let Some(shader) = metal.first() {
            bail!(
                "{} can't go in the watch app: compote only compiles Metal shaders for iOS.",
                shader.display()
            );
        }
        if project.config.icon_path.is_some() {
            eprintln!(
                "warning: the watch app has no icon: compote only makes the icons of iOS apps."
            );
        }
        Ok(Self {
            sdk,
            deployment_target,
        })
    }

    /// Builds the executable for each architecture and joins them. Gives the directory of
    /// SwiftPM's resource bundles, which are the same for both.
    pub fn run(
        &self,
        swift: &Swift,
        project: &Project,
        plan: &mut BundlePlan,
        tmp: &Path,
        swift_sdks: &Path,
        options: &BuildOptions,
    ) -> Result<PathBuf> {
        let directory = tmp.join(DIRECTORY);
        let target = plan.wrapper_target();
        let manifest = swiftpm::wrapper_manifest(
            &project.manifest_dir,
            Some(("watchOS", &self.deployment_target)),
            std::slice::from_ref(&target),
        )?;
        swiftpm::write_wrapper(&directory, &manifest, std::slice::from_ref(&target))?;
        let mut bins = Vec::new();
        for triple in WATCH_TRIPLES {
            println!("Building the watch app for {triple}");
            let build = SwiftBuild {
                swift,
                package_dir: &directory,
                swift_sdks,
                triple,
                release: options.release,
                verbose: options.verbose,
                module_cache: None,
            };
            build.run()?;
            bins.push(build.bin_path()?);
        }
        let slices: Vec<PathBuf> = bins.iter().map(|bin| bin.join(&target.name)).collect();
        let universal = directory.join("universal");
        join(&slices, &universal)?;
        plan.executable = Some(universal);
        bins.pop().context("A watch app has architectures")
    }
}

fn deployment_target(
    watch: &Watch,
    package: &PackageDescription,
    sdk: &DarwinSdk,
) -> Result<String> {
    let lowest = sdk.minimum_deployment_target.as_deref();
    let lowest = lowest.context("The watchOS SDK does not say which versions it supports")?;
    let explicit = watch.deployment_target.as_deref();
    let needed = package.watchos_deployment_target.as_deref();
    let target = explicit.or(needed).unwrap_or(lowest);
    if version_is_newer(lowest, target) {
        if explicit.is_none() {
            bail!(
                "Package.swift declares watchOS {target}, and the installed SDK builds for watchOS {lowest} and later: set watch.deploymentTarget to '{lowest}' or later in compote.yml."
            );
        }
        bail!(
            "compote.yml: watch.deploymentTarget is {target}, and the installed SDK builds for watchOS {lowest} and later."
        );
    }
    // SwiftPM would refuse it too, in the name of a package the user did not write.
    if let Some(needed) = needed
        && version_is_newer(needed, target)
    {
        bail!(
            "Package.swift needs watchOS {needed}, and the watch app is built for {target}: set watch.deploymentTarget to '{needed}' or later in compote.yml."
        );
    }
    Ok(target.to_owned())
}

/// Writes one executable with the architectures of all `slices`.
fn join(slices: &[PathBuf], to: &Path) -> Result<()> {
    let mut builder = apple_codesign::UniversalBinaryBuilder::default();
    for slice in slices {
        let data =
            std::fs::read(slice).with_context(|| format!("Could not read {}", slice.display()))?;
        builder
            .add_binary(data)
            .with_context(|| format!("{} is not an executable of Apple's", slice.display()))?;
    }
    let mut out = Vec::new();
    builder.write(&mut out)?;
    std::fs::write(to, out).with_context(|| format!("Could not write {}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::sdk::tests::{add_fake_watch, fake_sdk};

    const BASE: &str = "version: 1\nbundleID: com.example.app\nproduct: App\n";

    fn package() -> PackageDescription {
        let library = |name: &str| {
            serde_json::json!({
                "name": name, "targets": [name], "type": {"library": ["automatic"]}
            })
        };
        let target = |name: &str| {
            serde_json::json!({
                "name": name, "type": "regular", "dependencies": [], "path": name,
                "resources": [{"path": "r", "rule": {"process": {}}}]
            })
        };
        let json = serde_json::json!({
            "name": "P",
            "products": [library("App"), library("Clock"), library("Widget")],
            "targets": [target("App"), target("Clock"), target("Widget")],
        });
        PackageDescription::parse(json.to_string().as_bytes()).unwrap()
    }

    fn project(root: &Path, yaml: &str, environment: Option<&str>) -> Project {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("Package.swift"), "").unwrap();
        std::fs::write(root.join("compote.yml"), yaml).unwrap();
        Project::discover(root, environment).unwrap()
    }

    /// The Info.plists of the app and of its watch app, assembled from executables that are not.
    fn assembled(yaml: &str, files: &[(&str, &str)]) -> Result<(Dictionary, Dictionary)> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let project = project(&root, yaml, None);
        for (name, contents) in files {
            std::fs::write(root.join(name), contents).unwrap();
        }
        let ios = fake_sdk(&dir.path().join("sdk"));
        let watch = add_fake_watch(&ios);
        let package = package();
        let plans = project.plans(&package)?;
        let mut infos = Vec::new();
        for (plan, sdk) in [(&plans[0], &ios), (plans.last().unwrap(), &watch)] {
            let bin = dir.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join(plan.target_name()), "binary").unwrap();
            let app = dir.path().join(plan.target_name());
            super::super::assemble(
                &project, &package, sdk, plan, &app, &bin, "10.0", "arm64", None,
            )?;
            assert!(app.join(&plan.product.name).is_file());
            assert_eq!(std::fs::read(app.join("PkgInfo")).unwrap(), b"APPL????");
            let info = Value::from_file(app.join("Info.plist")).unwrap();
            infos.push(info.into_dictionary().unwrap());
        }
        let watch = infos.pop().unwrap();
        Ok((infos.pop().unwrap(), watch))
    }

    #[test]
    fn the_watch_app_goes_in_the_watch_directory() {
        let app = Path::new("App.app");
        assert_eq!(
            directory(app, "Clock"),
            Path::new("App.app/Watch/Clock.app")
        );
    }

    fn text<'a>(info: &'a Dictionary, key: &str) -> Option<&'a str> {
        info.get(key).and_then(Value::as_string)
    }

    #[test]
    fn the_info_plist_of_a_watch_app_is_generated() {
        let yaml = format!("{BASE}displayName: Name\nwatch:\n  product: Clock\n");
        let (app, watch) = assembled(&yaml, &[]).unwrap();
        assert_eq!(
            text(&watch, "CFBundleIdentifier"),
            Some("com.example.app.watchkitapp")
        );
        assert_eq!(
            text(&watch, "WKCompanionAppBundleIdentifier"),
            Some("com.example.app")
        );
        assert_eq!(watch["WKApplication"], Value::Boolean(true));
        assert!(!watch.contains_key("WKWatchOnly"));
        assert_eq!(text(&watch, "CFBundleDisplayName"), Some("Name"));
        assert_eq!(text(&watch, "CFBundleExecutable"), Some("Clock"));
        assert_eq!(text(&watch, "MinimumOSVersion"), Some("10.0"));
        assert_eq!(text(&watch, "DTPlatformName"), Some("watchos"));
        assert_eq!(text(&watch, "DTSDKName"), Some("watchos27.3"));
        assert_eq!(watch["UIDeviceFamily"], Value::Array(vec![4.into()]));
        assert_eq!(
            watch["CFBundleSupportedPlatforms"],
            Value::Array(vec!["WatchOS".into()])
        );
        // What is of iOS alone, and an architecture that not every watch has.
        for key in [
            "LSRequiresIPhoneOS",
            "UILaunchScreen",
            "UISupportedInterfaceOrientations",
            "UIRequiredDeviceCapabilities",
        ] {
            assert!(app.contains_key(key) && !watch.contains_key(key), "{key}");
        }
        for key in ["WKApplication", "ITSWatchOnlyContainer"] {
            assert!(!app.contains_key(key), "{key}");
        }
    }

    #[test]
    fn values_of_info_path_win() {
        let yaml = format!("{BASE}watch:\n  product: Clock\n  infoPath: W.plist\n");
        let plist = "<plist version=\"1.0\"><dict>
            <key>CFBundleIdentifier</key><string>com.example.app.mine</string>
            <key>WKCompanionAppBundleIdentifier</key><string>com.example.other</string>
            <key>WKApplication</key><false/>
            <key>Mine</key><string>kept</string></dict></plist>";
        let (_, watch) = assembled(&yaml, &[("W.plist", plist)]).unwrap();
        assert_eq!(
            text(&watch, "CFBundleIdentifier"),
            Some("com.example.app.mine")
        );
        assert_eq!(
            text(&watch, "WKCompanionAppBundleIdentifier"),
            Some("com.example.other")
        );
        assert_eq!(watch["WKApplication"], Value::Boolean(false));
        assert_eq!(text(&watch, "Mine"), Some("kept"));
    }

    #[test]
    fn a_watch_only_app_goes_in_a_container() {
        let yaml = "version: 1\nbundleID: com.example.app\nwatch:\n  product: Clock\n  \
                    displayName: Mine\n  watchOnly: true\n";
        let (app, watch) = assembled(yaml, &[]).unwrap();
        assert_eq!(app["ITSWatchOnlyContainer"], Value::Boolean(true));
        assert_eq!(app["LSApplicationLaunchProhibited"], Value::Boolean(true));
        assert_eq!(text(&app, "CFBundleExecutable"), Some("Clock"));
        assert_eq!(watch["WKWatchOnly"], Value::Boolean(true));
        assert!(!watch.contains_key("WKCompanionAppBundleIdentifier"));
        assert_eq!(text(&watch, "CFBundleDisplayName"), Some("Mine"));

        let dir = tempfile::tempdir().unwrap();
        // `product` names it when it is there, and is not built.
        for (more, name) in [("", "Clock"), ("product: Other\n", "Other")] {
            let project = project(dir.path(), &format!("{yaml}{more}"), None);
            let plans = project.plans(&package()).unwrap();
            assert_eq!(plans[0].product.name, name);
            assert_eq!(plans[0].wrapper_target().product, None);
            assert_eq!(plans[1].wrapper_target().product.as_deref(), Some("Clock"));
        }
    }

    #[test]
    fn the_bundle_id_starts_with_the_app_s() {
        let dir = tempfile::tempdir().unwrap();
        let id = |id: &str, environment: Option<&str>| {
            let yaml = format!(
                "{BASE}watch:\n  product: Clock\n{id}environments:\n  dev:\n    \
                 bundleIDSuffix: .dev\n  other:\n    bundleID: org.example\n"
            );
            let plans = project(dir.path(), &yaml, environment).plans(&package());
            plans.map(|plans| plans[1].bundle_id.clone())
        };
        let mine = "  bundleID: com.example.app.mine\n";
        assert_eq!(id(mine, None).unwrap(), "com.example.app.mine");
        assert_eq!(id(mine, Some("dev")).unwrap(), "com.example.app.dev.mine");
        assert_eq!(
            id("", Some("dev")).unwrap(),
            "com.example.app.dev.watchkitapp"
        );
        assert_eq!(id("", Some("other")).unwrap(), "org.example.watchkitapp");
        for (wrong, environment) in [
            ("  bundleID: com.example.apple\n", None),
            ("  bundleID: com.example.app\n", None),
            ("  bundleID: com.example.app.\n", None),
            (mine, Some("other")),
        ] {
            let error = id(wrong, environment).unwrap_err().to_string();
            assert!(error.contains("watch.bundleID"), "{error}");
        }
    }

    /// Signed as the others are, the watch app would reach a device with a profile that leaves
    /// the watch out.
    #[test]
    fn what_does_not_know_watch_apps_refuses_them() {
        let dir = tempfile::tempdir().unwrap();
        project(
            dir.path(),
            &format!("{BASE}watch:\n  product: Clock\n"),
            None,
        );
        let options = BuildOptions {
            signed: true,
            ..BuildOptions::default()
        };
        let error = super::super::build(dir.path(), &options).err().unwrap();
        assert!(
            error.to_string().contains("can't sign Apple Watch"),
            "{error}"
        );
        let error = super::super::generate_xcode_project(dir.path()).unwrap_err();
        assert!(error.to_string().contains("Apple Watch"), "{error}");
    }

    #[test]
    fn extensions_stay_ios_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "{BASE}watch:\n  product: Clock\nextensions:\n  - product: Widget\n    infoPath: x\n"
        );
        let plans = project(dir.path(), &yaml, None).plans(&package()).unwrap();
        let kinds: Vec<BundleKind> = plans.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [BundleKind::App, BundleKind::Extension, BundleKind::Watch]
        );
    }

    /// What `Build::prepare` says of a project whose `watch` has these lines more.
    fn prepared(dir: &Path, more: &str, needs: Option<&str>) -> Result<Build> {
        let yaml = format!("{BASE}watch:\n  product: Clock\n{more}");
        let project = project(&dir.join("project"), &yaml, None);
        let sdk = fake_sdk(&dir.join("sdk"));
        add_fake_watch(&sdk);
        let mut package = package();
        package.watchos_deployment_target = needs.map(str::to_owned);
        let watch = project.config.watch.as_ref().unwrap();
        let plans = project.plans(&package)?;
        Build::prepare(&project, watch, &plans[1], &package, &sdk)
    }

    #[test]
    fn the_deployment_target_follows_the_package_then_the_sdk() {
        let dir = tempfile::tempdir().unwrap();
        let target = |more: &str, needs: Option<&str>| {
            prepared(dir.path(), more, needs)
                .map(|build| build.deployment_target)
                .map_err(|error| error.to_string())
        };
        assert_eq!(target("", None).unwrap(), "9.0");
        assert_eq!(target("", Some("11.0")).unwrap(), "11.0");
        let ten = "  deploymentTarget: '10.0'\n";
        assert_eq!(target(ten, Some("10.0")).unwrap(), "10.0");
        for (more, needs) in [
            ("  deploymentTarget: '8.0'\n", None),
            ("", Some("8.0")),
            (ten, Some("11.0")),
        ] {
            let error = target(more, needs).unwrap_err();
            assert!(error.contains("watch.deploymentTarget"), "{error}");
        }
    }

    #[test]
    fn what_is_compiled_for_ios_alone_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(root.join("W.xcassets")).unwrap();
        std::fs::create_dir_all(root.join("Clock")).unwrap();
        std::fs::write(root.join("W.metal"), "").unwrap();
        for name in ["W.xcassets", "W.metal"] {
            let more = format!("  resources: [{name}]\n");
            let error = prepared(dir.path(), &more, None).err().unwrap().to_string();
            assert!(error.contains(name), "{error}");
        }
        assert!(prepared(dir.path(), "", None).is_ok());
        std::fs::write(root.join("Clock/Wave.metal"), "").unwrap();
        let error = prepared(dir.path(), "", None).err().unwrap().to_string();
        assert!(error.contains("Wave.metal"), "{error}");
    }

    /// A catalog that a package brings is only seen once SwiftPM has built it.
    #[test]
    fn a_catalog_of_a_package_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!("{BASE}watch:\n  product: Clock\n");
        let project = project(dir.path(), &yaml, None);
        let plans = project.plans(&package()).unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(bin.join("P_Clock.bundle/Media.xcassets")).unwrap();
        let bundles = ["P_Clock.bundle".to_owned()];
        let error = plans[1].catalogs(dir.path(), &bin, &bundles).err().unwrap();
        assert!(error.to_string().contains("Media.xcassets"), "{error}");
    }

    #[test]
    fn joins_the_two_architectures() {
        let dir = tempfile::tempdir().unwrap();
        // Mach-O headers without load commands: arm64_32 (ILP32) and arm64.
        let slice = |name: &str, words: &[u32]| {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            (path, bytes)
        };
        let (a, a_bytes) = slice("a", &[0xfeed_face, 0x0200_000c, 1, 2, 0, 0, 0, 0, 0]);
        let (b, b_bytes) = slice("b", &[0xfeed_facf, 0x0100_000c, 0, 2, 0, 0, 0, 0, 0]);
        let to = dir.path().join("universal");
        join(&[a, b], &to).unwrap();
        let data = std::fs::read(&to).unwrap();
        let word = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((word(0), word(4)), (0xcafe_babe, 2));
        for (entry, cpu, bytes) in [(8, 0x0200_000c, a_bytes), (28, 0x0100_000c, b_bytes)] {
            assert_eq!(word(entry), cpu);
            let (offset, size) = (word(entry + 8), word(entry + 12));
            assert_eq!(offset % 0x4000, 0);
            assert_eq!(data[offset..offset + size], bytes);
        }
        let not = dir.path().join("not");
        std::fs::write(&not, "text").unwrap();
        assert!(join(&[not], &to).is_err());
    }
}
