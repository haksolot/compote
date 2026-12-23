//! Plans of made-up projects, and one real build of `tests/fixtures/xcode/Kitchen`.

use std::path::{Path, PathBuf};

use super::plan::{Kind, Layout, Plan, Request, plan};
use super::project::PhaseKind;
use super::{Options, Scripts, info};
use crate::build::sdk::tests::fake_sdk;

fn kitchen(to: &Path) -> PathBuf {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xcode/Kitchen");
    crate::build::copy_recursively(&fixture, to).unwrap();
    to.join("Kitchen.xcodeproj")
}

struct Fixture {
    dir: tempfile::TempDir,
    container: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let container = kitchen(&dir.path().join("Kitchen"));
        Self { dir, container }
    }

    fn plan(&self, scheme: Option<&str>, scripts: Option<Scripts>) -> anyhow::Result<Plan> {
        let sdk = fake_sdk(self.dir.path());
        plan(&Request {
            container: &self.container,
            scheme,
            configuration: "Debug",
            arch: "arm64",
            scripts,
            sdk: &sdk,
            layout: &Layout {
                products: self.dir.path().join("Products"),
                intermediates: self.dir.path().join("Intermediates"),
            },
        })
    }

    fn error(&self) -> String {
        match self.plan(None, Some(Scripts::Skip)) {
            Ok(_) => panic!("the plan should have failed"),
            Err(error) => format!("{error:#}"),
        }
    }

    /// Replaces text of the project file.
    fn edit(&self, from: &str, to: &str) {
        let path = self.container.join("project.pbxproj");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{from} is not in the fixture");
        std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
    }

    fn add(&self, path: &str, contents: &str) {
        let path = self.dir.path().join("Kitchen").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
}

#[test]
fn plans_what_the_app_needs_in_order() {
    let fixture = Fixture::new();
    for scheme in [None, Some("Kitchen")] {
        let plan = fixture.plan(scheme, Some(Scripts::Run)).unwrap();
        let order: Vec<_> = plan
            .units
            .iter()
            .map(|u| (u.product.as_str(), u.kind))
            .collect();
        // The test bundle, which nothing needs, is not there and stops nothing.
        assert_eq!(
            order,
            [
                ("KitchenWidget.appex", Kind::Extension),
                ("Mixed.framework", Kind::Framework),
                ("libLegacy.a", Kind::StaticLibrary),
                ("Kitchen.app", Kind::App),
            ]
        );
        assert_eq!(plan.units[plan.app].product, "Kitchen.app");
        let settings = &plan.units[plan.app].settings;
        assert_eq!(settings.string("KITCHEN_SETTING"), "device");
        assert_eq!(
            settings.list("SWIFT_ACTIVE_COMPILATION_CONDITIONS"),
            ["DEBUG", "KITCHEN_SINK"]
        );
    }
}

#[test]
fn info_plist_joins_the_file_and_the_settings() {
    let fixture = Fixture::new();
    let plan = fixture.plan(None, Some(Scripts::Run)).unwrap();
    let sdk = fake_sdk(fixture.dir.path());
    let app = info::generate(&plan.units[plan.app].settings, &sdk, true).unwrap();
    let get = |key: &str| app.get(key).unwrap_or_else(|| panic!("no {key}"));
    for (key, value) in [
        ("CFBundleDisplayName", "Kitchen Sink"),
        ("CFBundleExecutable", "Kitchen"),
        ("CFBundleIdentifier", "com.example.Kitchen"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", "1.2"),
        ("CFBundleVersion", "3"),
        ("KitchenSetting", "device in Debug"),
        ("MinimumOSVersion", "17.0"),
        ("DTPlatformName", "iphoneos"),
    ] {
        assert_eq!(get(key).as_string(), Some(value), "{key}");
    }
    assert_eq!(
        get("UISupportedInterfaceOrientations~ipad")
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(get("UILaunchScreen").as_dictionary().unwrap().is_empty());
    assert_eq!(get("UIDeviceFamily").as_array().unwrap().len(), 2);

    let widget = info::generate(&plan.units[0].settings, &sdk, false).unwrap();
    let kind = widget.get("CFBundlePackageType").unwrap();
    assert_eq!(kind.as_string(), Some("XPC!"));
    assert!(widget.contains_key("NSExtension"));
    assert!(!widget.contains_key("LSRequiresIPhoneOS"));
}

#[test]
fn a_script_phase_waits_for_a_choice() {
    let fixture = Fixture::new();
    let error = match fixture.plan(None, None) {
        Ok(_) => panic!("the script phase should have stopped the plan"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("'Stamp the app'"), "{error}");
    assert!(error.contains("--scripts run") && error.contains("--scripts skip"));
}

#[test]
fn names_everything_it_cannot_build() {
    let fixture = Fixture::new();
    fixture.add("App/Main.storyboard", "<document/>");
    fixture.add("App/Strings.xcstrings", "{}");
    fixture.add(
        "App/Assets.xcassets/Song.dataset/Contents.json",
        r#"{"data":[{"filename":"song.mid","idiom":"universal"}]}"#,
    );
    fixture.edit(
        "/* The app: a folder",
        "Rule = {isa = PBXBuildRule; name = Protobuf; }; /*",
    );
    fixture.edit("buildRules = ();", "buildRules = (Rule);");
    let error = fixture.error();
    for name in [
        "Main.storyboard",
        "Strings.xcstrings",
        "Song.dataset: data sets are not compiled",
        "'Protobuf'",
    ] {
        assert!(error.contains(name), "{name} is not in:\n{error}");
    }
}

/// In a synchronized folder a shader goes to the sources, as in Xcode.
#[test]
fn finds_the_shaders_of_the_app() {
    let fixture = Fixture::new();
    let shader = |plan: Plan| plan.first_shader();
    assert_eq!(
        shader(fixture.plan(None, Some(Scripts::Run)).unwrap()),
        None
    );
    fixture.add("App/Views/Wave.metal", "");
    let found = shader(fixture.plan(None, Some(Scripts::Run)).unwrap());
    assert_eq!(found.as_deref(), Some("Wave.metal"));
}

#[test]
fn a_target_of_an_unknown_kind_stops_only_when_needed() {
    let fixture = Fixture::new();
    fixture.edit("target = WidgetTarget; };", "target = TestsTarget; };");
    let error = fixture.error();
    assert!(error.contains("KitchenTests is a test bundle"), "{error}");
}

#[test]
fn missing_files_and_schemes_are_named() {
    let fixture = Fixture::new();
    std::fs::remove_file(fixture.dir.path().join("Kitchen/Mixed/MIXCounter.m")).unwrap();
    assert!(
        fixture
            .error()
            .contains("MIXCounter.m is in the project but not on the disk")
    );
    let error = match fixture.plan(Some("Nope"), None) {
        Ok(_) => panic!("there is no such scheme"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("The project has: Kitchen."), "{error}");
}

/// Builds the fixture for real: `cargo test -p compote -- --ignored builds_the_kitchen`.
/// `COMPOTE_TEST_KITCHEN` names a directory to build it in, and to leave the app in.
#[test]
#[ignore = "needs the Swift toolchain and the Darwin SDK that compote setup installs"]
fn builds_the_kitchen() {
    let temporary = tempfile::tempdir().unwrap();
    let root = std::env::var_os("COMPOTE_TEST_KITCHEN")
        .map_or_else(|| temporary.path().join("Kitchen"), PathBuf::from);
    let container = kitchen(&root);
    let result = super::build(
        &root,
        &container,
        &Options {
            scheme: Some("Kitchen"),
            release: false,
            verbose: false,
            scripts: Some(Scripts::Run),
            triple: crate::build::DEFAULT_TRIPLE,
        },
    )
    .unwrap();
    assert_eq!(result.bundle_id, "com.example.Kitchen");
    for file in [
        "Kitchen",
        "Info.plist",
        "PkgInfo",
        "_CodeSignature/CodeResources",
        "fr.lproj/Localizable.strings",
        "Pantry_Pantry.bundle/shelf.txt",
        "Assets.car",
        "Pantry_Pantry.bundle/Assets.car",
        "Frameworks/Mixed.framework/Assets.car",
        "Frameworks/Mixed.framework/Mixed",
        "Frameworks/Mixed.framework/Info.plist",
        "Frameworks/Mixed.framework/_CodeSignature/CodeResources",
        "PlugIns/KitchenWidget.appex/KitchenWidget",
        "PlugIns/KitchenWidget.appex/Pantry_Pantry.bundle/shelf.txt",
        "PlugIns/KitchenWidget.appex/_CodeSignature/CodeResources",
        "script.txt",
    ] {
        assert!(result.app.join(file).is_file(), "{file} is not in the app");
    }
    assert!(
        !result
            .app
            .join("Pantry_Pantry.bundle/Pantry.xcassets")
            .exists()
    );
    let stamp = std::fs::read_to_string(result.app.join("script.txt")).unwrap();
    assert_eq!(stamp.trim(), "Kitchen Debug");
    assert!(
        !result
            .app
            .join("Frameworks/Mixed.framework/Headers")
            .exists()
    );
}

#[test]
fn a_generated_project_reads_back_as_the_app_it_describes() {
    use super::generate::{Bundle, write};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("My App");
    std::fs::create_dir_all(root.join("Media")).unwrap();
    std::fs::create_dir_all(root.join("App.xcassets")).unwrap();
    std::fs::write(root.join("icon.png"), "").unwrap();
    std::fs::write(root.join("Package.swift"), "").unwrap();
    let mut widget_info = plist::Dictionary::new();
    widget_info.insert("NSExtension".into(), plist::Dictionary::new().into());
    widget_info.insert("CFBundleVersion".into(), "7".into());
    let bundle = |product: &str, is_extension: bool, info, resources: &[&str]| Bundle {
        product: product.into(),
        bundle_id: format!("com.example.{product}"),
        is_extension,
        info,
        resources: resources.iter().map(|r| (*r).to_owned()).collect(),
        entitlements: None,
        app_icon: (!is_extension).then(|| "Icon".to_owned()),
        accent_color: None,
    };
    let workspace = write(
        &root,
        "17.0",
        &[
            bundle(
                "Demo",
                false,
                plist::Dictionary::new(),
                &["Media", "App.xcassets", "icon.png", "icon.png"],
            ),
            bundle("DemoWidget", true, widget_info, &[]),
        ],
    )
    .unwrap();
    assert_eq!(workspace, root.join("compote/Demo.xcworkspace"));

    let sdk = fake_sdk(dir.path());
    let layout = Layout {
        products: dir.path().join("Products"),
        intermediates: dir.path().join("Intermediates"),
    };
    let plan = plan(&Request {
        container: &workspace,
        scheme: Some("Demo-App"),
        configuration: "Release",
        arch: "arm64",
        scripts: None,
        sdk: &sdk,
        layout: &layout,
    })
    .unwrap();
    let products: Vec<_> = plan.units.iter().map(|u| u.product.as_str()).collect();
    assert_eq!(products, ["DemoWidget.appex", "Demo.app"]);
    let app = &plan.units[plan.app];
    let copied: Vec<_> = app.target.phases[2]
        .inputs
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(copied, ["Media", "icon.png"]);
    // Xcode compiles a catalog only in this phase and with this type.
    let compiled = &app.target.phases[3];
    assert_eq!(compiled.kind, PhaseKind::Resources);
    assert_eq!(compiled.inputs.len(), 1);
    assert_eq!(compiled.inputs[0].file_type, "folder.assetcatalog");
    let icon = app.settings.string("ASSETCATALOG_COMPILER_APPICON_NAME");
    assert_eq!(icon, "Icon");
    assert_eq!(app.target.packages[0].name, "Demo");
    let info = info::generate(&app.settings, &sdk, true).unwrap();
    assert_eq!(
        info["CFBundleIdentifier"].as_string(),
        Some("com.example.Demo")
    );
    assert!(info.contains_key("UILaunchScreen"));
    let widget = info::generate(&plan.units[0].settings, &sdk, false).unwrap();
    assert_eq!(widget["CFBundleVersion"].as_string(), Some("7"));
}

#[test]
fn a_generated_project_stays_in_compote() {
    use super::generate::{Bundle, write};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    for name in ["../../../escaped", "..", "a/b", "C:x"] {
        let bundle = Bundle {
            product: name.into(),
            bundle_id: "com.example.app".into(),
            is_extension: false,
            info: plist::Dictionary::new(),
            resources: Vec::new(),
            entitlements: None,
            app_icon: None,
            accent_color: None,
        };
        let result = write(&root, "17.0", &[bundle]);
        let beside: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(beside.len(), 1, "{name}: {beside:?}");
        let error = result.expect_err("it should have been refused").to_string();
        assert!(error.contains(name), "{error}");
    }
}
