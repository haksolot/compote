//! Projects made to write or delete outside of `compote/`: each is refused by the name that
//! would do it, and leaves everything else as it was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::compile::Builder;
use super::packages::Packages;
use super::{Options, Scripts, prepare};
use crate::build::guard::tests::link;
use crate::build::sdk::tests::fake_sdk;
use crate::toolchain::{Source, Swift};

/// From `Products` to the directory that holds the project, whose neighbour is `victim`.
const OUT: &str = "../../../../../../victim";

struct Hostile {
    dir: tempfile::TempDir,
    target: String,
    product_type: String,
    settings: Vec<(String, String)>,
    /// More objects, and the build phases among them.
    objects: String,
    phases: String,
    metal: Option<crate::metal::Metal>,
}

impl Hostile {
    fn new() -> Self {
        let this = Self {
            dir: tempfile::tempdir().unwrap(),
            target: "App".into(),
            product_type: "application".into(),
            settings: vec![
                ("GENERATE_INFOPLIST_FILE".into(), "YES".into()),
                ("PRODUCT_BUNDLE_IDENTIFIER".into(), "com.example.app".into()),
            ],
            objects: String::new(),
            phases: String::new(),
            metal: None,
        };
        std::fs::create_dir_all(this.root()).unwrap();
        std::fs::create_dir_all(this.path("victim/deep")).unwrap();
        std::fs::write(this.path("victim/deep/keep.txt"), "keep").unwrap();
        std::fs::write(this.root().join("file.txt"), "a file").unwrap();
        this
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn root(&self) -> PathBuf {
        self.path("project")
    }

    fn set(mut self, name: &str, value: &str) -> Self {
        self.settings.push((name.into(), value.into()));
        self
    }

    /// Adds a phase with one file of the project's.
    fn phase(mut self, id: &str, fields: &str) -> Self {
        self.objects += &format!(
            "\"{id}\" = {{ {fields} files = (BF); }}; BF = {{ isa = PBXBuildFile; fileRef = F; settings = {{ ATTRIBUTES = (Public); }}; }};\n"
        );
        self.phases += &format!("\"{id}\",");
        self
    }

    /// Adds a shader and a compiler for it. The app then lacks only its code.
    fn shader(mut self, flags: &str) -> Self {
        self.objects += &format!(
            "S = {{ isa = PBXSourcesBuildPhase; files = (SB); }}; SB = {{ isa = PBXBuildFile; fileRef = SF; settings = {{ COMPILER_FLAGS = \"{flags}\"; }}; }}; SF = {{ isa = PBXFileReference; path = Wave.metal; sourceTree = SOURCE_ROOT; }};\n"
        );
        self.phases += "S,";
        std::fs::write(self.root().join("Wave.metal"), "wave").unwrap();
        self.metal = Some(crate::metal::tests::fake(&self.root().join("compote/tool")));
        self
    }

    fn write(&self) -> PathBuf {
        let container = self.root().join("App.xcodeproj");
        std::fs::create_dir_all(&container).unwrap();
        let settings: String = self
            .settings
            .iter()
            .map(|(k, v)| format!("\"{k}\" = \"{}\"; ", v.replace('\\', "\\\\")))
            .collect();
        std::fs::write(
            container.join("project.pbxproj"),
            format!(
                "{{ objects = {{
P = {{ isa = PBXProject; buildConfigurationList = L; mainGroup = G; targets = (T); }};
L = {{ isa = XCConfigurationList; buildConfigurations = (C); }};
C = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ {settings} }}; }};
G = {{ isa = PBXGroup; children = (F, {}); sourceTree = \"<group>\"; }};
F = {{ isa = PBXFileReference; path = file.txt; sourceTree = \"<group>\"; }};
T = {{ isa = PBXNativeTarget; name = \"{}\"; productType = \"com.apple.product-type.{}\"; buildPhases = ({}); }};
{} }}; rootObject = P; }}",
                if self.metal.is_some() { "SF" } else { "" },
                self.target.replace('\\', "\\\\"),
                self.product_type,
                self.phases,
                self.objects
            ),
        )
        .unwrap();
        container
    }

    /// Everything but what compote writes in `project/compote`.
    fn outside(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(directory: &Path, skip: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path == skip {
                    continue;
                }
                if path.is_dir() {
                    out.insert(path.clone(), Vec::new());
                    walk(&path, skip, out);
                } else {
                    out.insert(path.clone(), std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(self.dir.path(), &self.root().join("compote"), &mut out);
        out
    }

    /// Goes as far as a build can without a toolchain; checks nothing outside changed.
    fn attempt(&self) -> Result<(), String> {
        let container = self.write();
        let sdk = fake_sdk(&self.path("sdk"));
        let before = self.outside();
        let result = (|| -> anyhow::Result<()> {
            let options = Options {
                scheme: None,
                release: false,
                verbose: false,
                scripts: Some(Scripts::Run),
                triple: "arm64-apple-ios",
            };
            let prepared = prepare(&self.root(), &container, &options, &sdk)?;
            let swift = Swift {
                exe: self.path("no/swift"),
                path: Vec::new(),
                env: Vec::new(),
                source: Source::Variable,
                host_flags: Vec::new(),
            };
            let mut packages = Packages::default();
            packages.libraries = vec![None; prepared.plan.units.len()];
            let builder = Builder {
                plan: &prepared.plan,
                swift: &swift,
                sdk: &sdk,
                packages: &packages,
                layout: &prepared.layout,
                metal: self.metal.as_ref(),
                module_cache: &prepared.directory.join("cache"),
                arch: "arm64",
                scripts: Some(Scripts::Run),
                verbose: false,
            };
            for index in 0..prepared.plan.units.len() {
                builder.build(index)?;
            }
            Ok(())
        })();
        let after = self.outside();
        let lost: Vec<_> = before.keys().filter(|k| !after.contains_key(*k)).collect();
        let new: Vec<_> = after.keys().filter(|k| !before.contains_key(*k)).collect();
        assert!(
            lost.is_empty() && new.is_empty() && before == after,
            "outside of compote/: removed {lost:?}, added {new:?}; the build said {result:?}"
        );
        result.map_err(|e| format!("{e:#}"))
    }

    /// The attempt fails, with `expected` in its message.
    fn refused(&self, expected: &str) {
        let error = self.attempt().expect_err("it should have been refused");
        assert!(error.contains(expected), "'{expected}' is not in: {error}");
    }
}

#[test]
fn a_harmless_project_only_lacks_sources() {
    Hostile::new()
        .phase("R", "isa = PBXResourcesBuildPhase;")
        .refused("has no source files");
}

#[test]
fn product_names_stay_in_the_build_directory() {
    Hostile::new()
        .set("WRAPPER_NAME", OUT)
        .refused("WRAPPER_NAME");
    Hostile::new()
        .set("PRODUCT_NAME", OUT)
        .refused("PRODUCT_NAME");
    let hostile = Hostile::new();
    let absolute = hostile.path("victim").to_string_lossy().into_owned();
    hostile
        .set("WRAPPER_NAME", &absolute)
        .refused("WRAPPER_NAME");
}

#[test]
fn an_app_cannot_take_the_place_of_another_folder_of_compote() {
    // compote/crashes holds the user's crash reports.
    for name in ["crashes", ".compote-tmp"] {
        Hostile::new()
            .set("WRAPPER_NAME", name)
            .refused("WRAPPER_NAME");
    }
}

#[test]
fn names_that_are_no_plain_file_name_are_refused() {
    for name in [
        "..", ".", "C:x", "a\\b", "a/b", "NUL", "com1.app", ".. ", "x.",
    ] {
        Hostile::new()
            .set("EXECUTABLE_NAME", name)
            .refused("EXECUTABLE_NAME");
    }
}

#[test]
fn module_and_header_names_stay_in_the_build_directory() {
    for setting in ["PRODUCT_MODULE_NAME", "SWIFT_OBJC_INTERFACE_HEADER_NAME"] {
        Hostile::new().set(setting, OUT).refused(setting);
    }
    let mut library = Hostile::new().set("EXECUTABLE_NAME", OUT);
    library.product_type = "library.static".into();
    // No app: only its own refusal matters, and nothing outside changes.
    assert!(library.attempt().is_err());
}

#[test]
fn target_names_may_hold_anything_and_stay_in_the_build_directory() {
    let mut hostile = Hostile::new().set("PRODUCT_NAME", "App");
    hostile.target = format!("../{OUT}/new");
    hostile.refused("has no source files");
}

#[test]
fn settings_cannot_move_the_build_directories() {
    for setting in [
        "TARGET_TEMP_DIR",
        "DERIVED_FILE_DIR",
        "OBJROOT",
        "TARGET_BUILD_DIR",
    ] {
        let hostile = Hostile::new();
        let elsewhere = hostile.path("victim/moved").to_string_lossy().into_owned();
        hostile
            .set(setting, &elsewhere)
            .refused("has no source files");
    }
}

#[test]
fn script_identifiers_stay_in_the_build_directory() {
    let hostile = Hostile::new().phase(
        &format!("x/../../../{OUT}/script"),
        "isa = PBXShellScriptBuildPhase; shellPath = /bin/sh; shellScript = \"exit 0\";",
    );
    assert!(hostile.attempt().is_err());
}

#[test]
fn copy_phases_stay_in_the_build_directory() {
    let copy = |path: &str, folder: &str| {
        format!("isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = {folder}; dstPath = \"{path}\";")
    };
    for folder in ["1", "10", "16"] {
        Hostile::new()
            .phase("C1", &copy(&format!("../{OUT}"), folder))
            .refused("outside of the build directory");
    }
    let hostile = Hostile::new();
    let absolute = hostile.path("victim").to_string_lossy().replace('\\', "/");
    // On Unix the leading slash is dropped, as Xcode does, and the copy stays in the app.
    assert!(
        hostile
            .phase("C1", &copy(&absolute, "1"))
            .attempt()
            .is_err()
    );
}

#[test]
fn files_of_the_project_have_a_name() {
    // A path that ends with `..` would be copied over the bundle itself.
    for path in ["..", "sub/../../victim/deep/.."] {
        let mut hostile = Hostile::new().phase("H", "isa = PBXHeadersBuildPhase;");
        hostile.objects += &format!(
            "F = {{ isa = PBXFileReference; path = \"{path}\"; sourceTree = \"<group>\"; }};\n"
        );
        hostile.refused("a file of the project");
    }
}

#[test]
fn a_folder_is_not_copied_into_itself() {
    let mut hostile = Hostile::new().phase("R", "isa = PBXResourcesBuildPhase;");
    hostile.objects +=
        "F = { isa = PBXFileReference; path = \"../project\"; sourceTree = \"<group>\"; };\n";
    hostile.refused("Could not copy");
}

#[test]
fn links_in_the_build_directory_are_not_followed() {
    // The project brings compote/, or a folder in it, as a link to someone else's.
    for (at, below) in [
        ("compote", ".compote-tmp/xcode/Debug/Products/App.app"),
        ("compote/.compote-tmp/xcode/Debug/Products", "App.app"),
    ] {
        let hostile = Hostile::new();
        let app = hostile.path("victim").join(below);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("keep.txt"), "keep").unwrap();
        let place = hostile.root().join(at);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        link(&hostile.path("victim"), &place);
        hostile.refused("is a link");
    }
}

#[test]
fn links_deep_in_the_build_directory_are_refused() {
    // Left where compote would write through them later in the build.
    for at in [
        "Intermediates/App/App/App.resp",
        "Intermediates/App/App/DerivedSources/deep/x",
        "Products/Other.framework",
        "Packages/Package.swift",
        "Packages/.build",
    ] {
        let hostile = Hostile::new();
        let place = hostile
            .root()
            .join("compote/.compote-tmp/xcode/Debug")
            .join(at);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        link(&hostile.path("victim"), &place);
        hostile.refused("is a link");
    }
}

#[test]
fn shaders_are_compiled_in_the_bundle_and_nowhere_else() {
    let library = "compote/.compote-tmp/xcode/Debug/Products/App.app";
    let good = Hostile::new()
        .set("MTL_FAST_MATH", "NO")
        .set("IPHONEOS_DEPLOYMENT_TARGET", "17.0")
        .shader("-DONE=1");
    good.refused("has no source files");
    let built = good.root().join(library).join("default.metallib");
    assert_eq!(std::fs::read_to_string(built).unwrap(), "LIBAIR(wave)");
    let runs = crate::metal::tests::runs(good.metal.as_ref().unwrap());
    for flag in ["-DONE=1", "-fmetal-math-mode=safe", "air64-apple-ios17.0"] {
        assert!(runs[0].iter().any(|a| a == flag), "{flag}: {runs:?}");
    }
    let named = Hostile::new()
        .set("METAL_LIBRARY_FILE_BASE", "Mine")
        .shader("");
    named.refused("has no source files");
    assert!(named.root().join(library).join("Mine.metallib").is_file());

    for name in [OUT, "a/b", "NUL", ".."] {
        Hostile::new()
            .set("METAL_LIBRARY_FILE_BASE", name)
            .shader("")
            .refused("METAL_LIBRARY_FILE_BASE");
    }
    Hostile::new().shader("-o ../../victim/x").refused("'-o'");
    Hostile::new()
        .set("MTL_COMPILER_FLAGS", "-Wp,-MD,../../victim/x")
        .shader("")
        .refused("MTL_COMPILER_FLAGS");
    Hostile::new()
        .set("MTLLINKER_FLAGS", "-o ../../victim/x")
        .shader("")
        .refused("MTLLINKER_FLAGS");
}
