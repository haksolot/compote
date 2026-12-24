//! `compote dev generate-xcode-project`: an Xcode workspace for a Swift package's app, to open
//! it in Xcode. Same layout as the Swift implementation's
//! (swift/Sources/XToolSupport/SwiftPMBuildDescriber+XcodeProject.swift): one target per bundle,
//! which links the package's product and has no source of its own.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use plist::{Dictionary, Value};
use sha2::{Digest, Sha256};

use super::pbxproj::{self, Dict, Node};
use crate::build::guard;
use crate::build::infoplist::plist_setting;
use crate::build::sdk::write_if_changed;

/// A bundle of the project: the app first, then its extensions.
pub struct Bundle {
    pub product: String,
    pub bundle_id: String,
    pub is_extension: bool,
    /// compote.yml's Info.plist, with its `info` and icon.
    pub info: Dictionary,
    /// Paths of compote.yml, relative to its directory or absolute.
    pub resources: Vec<String>,
    pub entitlements: Option<String>,
    /// The names of the app icon and the accent color in the asset catalogs of `resources`.
    pub app_icon: Option<String>,
    pub accent_color: Option<String>,
}

impl Bundle {
    fn target(&self) -> String {
        let kind = if self.is_extension {
            "Extension"
        } else {
            "App"
        };
        format!("{}-{kind}", self.product)
    }

    fn file(&self) -> String {
        let extension = if self.is_extension { "appex" } else { "app" };
        format!("{}.{extension}", self.product)
    }
}

/// An object ID like Xcode's, always the same for the same object.
fn id(name: &str) -> String {
    Sha256::digest(name.as_bytes())[..12]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

#[derive(Default)]
struct Objects(Dict);

impl Objects {
    /// Adds the object `name`, of kind `isa`, and gives its ID.
    fn add(&mut self, name: &str, isa: &str, fields: Vec<(&str, Node)>) -> String {
        let id = id(name);
        let mut object = Dict::from([("isa".to_owned(), isa.into())]);
        object.extend(fields.into_iter().map(|(k, v)| (k.to_owned(), v)));
        self.0.insert(id.clone(), Node::Dict(object));
        id
    }

    fn configurations(&mut self, owner: &str, settings: &Dict) -> String {
        let ids = ["Debug", "Release"].map(|name| {
            self.add(
                &format!("{owner} {name}"),
                "XCBuildConfiguration",
                vec![
                    ("name", name.into()),
                    ("buildSettings", Node::Dict(settings.clone())),
                ],
            )
        });
        self.add(
            &format!("{owner} configurations"),
            "XCConfigurationList",
            vec![
                ("buildConfigurations", list(ids)),
                ("defaultConfigurationIsVisible", "0".into()),
                ("defaultConfigurationName", "Debug".into()),
            ],
        )
    }
}

fn list<S: Into<String>>(items: impl IntoIterator<Item = S>) -> Node {
    Node::Array(items.into_iter().map(|i| Node::String(i.into())).collect())
}

/// Path from the project's directory, `compote/.compote-tmp`, to a path of compote.yml.
fn from_project(path: &str) -> String {
    let path = path.replace('\\', "/");
    if Path::new(&path).is_absolute() {
        path
    } else {
        format!("../../{path}")
    }
}

fn build_settings(bundle: &Bundle) -> Dict {
    let mut out = Dict::new();
    let mut set = |name: &str, value: Node| {
        out.insert(name.to_owned(), value);
    };
    let info = &bundle.info;
    for (setting, key, default) in [
        (
            "PRODUCT_BUNDLE_IDENTIFIER",
            "CFBundleIdentifier",
            bundle.bundle_id.as_str(),
        ),
        ("CURRENT_PROJECT_VERSION", "CFBundleVersion", "1"),
        ("MARKETING_VERSION", "CFBundleShortVersionString", "1.0.0"),
    ] {
        set(setting, plist_setting(info, key, setting, default).into());
    }
    set("PRODUCT_NAME", bundle.product.as_str().into());
    set("GENERATE_INFOPLIST_FILE", "YES".into());
    set(
        "INFOPLIST_FILE",
        format!("{}/Info.plist", bundle.product).into(),
    );
    set("CODE_SIGN_STYLE", "Automatic".into());
    let families: Vec<String> = info
        .get("UIDeviceFamily")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_signed_integer())
                .map(|v| v.to_string())
                .collect()
        })
        .filter(|f: &Vec<String>| !f.is_empty())
        .unwrap_or_else(|| vec!["1".into(), "2".into()]);
    set("TARGETED_DEVICE_FAMILY", families.join(",").into());
    let mut paths = vec!["$(inherited)", "@executable_path/Frameworks"];
    if bundle.is_extension {
        paths.push("@executable_path/../../Frameworks");
        set("APPLICATION_EXTENSION_API_ONLY", "YES".into());
        set("SKIP_INSTALL", "YES".into());
    } else {
        if !info.contains_key("UILaunchScreen") {
            set("INFOPLIST_KEY_UILaunchScreen_Generation", "YES".into());
        }
        const PORTRAIT: &str = "UIInterfaceOrientationPortrait";
        if !info.contains_key("UISupportedInterfaceOrientations") {
            set(
                "INFOPLIST_KEY_UISupportedInterfaceOrientations",
                PORTRAIT.into(),
            );
        }
        if !info.contains_key("UISupportedInterfaceOrientations~ipad") {
            let all = format!(
                "{PORTRAIT} {PORTRAIT}UpsideDown UIInterfaceOrientationLandscapeLeft UIInterfaceOrientationLandscapeRight"
            );
            set(
                "INFOPLIST_KEY_UISupportedInterfaceOrientations_iPad",
                all.into(),
            );
        }
    }
    set("LD_RUNPATH_SEARCH_PATHS", list(paths));
    if let Some(path) = &bundle.entitlements {
        set("CODE_SIGN_ENTITLEMENTS", from_project(path).into());
    }
    if let Some(name) = &bundle.app_icon {
        set("ASSETCATALOG_COMPILER_APPICON_NAME", name.as_str().into());
        // The others as alternate icons, as `compote dev build` does.
        set(
            "ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS",
            "YES".into(),
        );
    }
    if let Some(name) = &bundle.accent_color {
        set(
            "ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME",
            name.as_str().into(),
        );
    }
    out
}

/// The project of `bundles`, whose package is at `root`.
fn project(root: &Path, deployment_target: &str, bundles: &[Bundle]) -> Dict {
    let mut objects = Objects::default();
    let group = || ("sourceTree", Node::from("<group>"));
    let (mut groups, mut products, mut targets) = (Vec::new(), Vec::new(), Vec::new());
    let package = objects.add(
        "package",
        "XCLocalSwiftPackageReference",
        vec![("relativePath", "../..".into())],
    );
    for bundle in bundles {
        let target = bundle.target();
        let source = objects.add(
            &format!("{target} empty.c"),
            "PBXFileReference",
            vec![
                ("lastKnownFileType", "sourcecode.c.c".into()),
                ("path", "empty.c".into()),
                group(),
            ],
        );
        let info = objects.add(
            &format!("{target} Info.plist"),
            "PBXFileReference",
            vec![
                ("lastKnownFileType", "text.plist.xml".into()),
                ("path", "Info.plist".into()),
                group(),
            ],
        );
        let mut children = vec![source.clone(), info];
        let (mut copies, mut catalogs) = (Vec::new(), Vec::new());
        let mut seen = Vec::new();
        for path in &bundle.resources {
            let place = super::project::normalize(&root.join(path));
            if seen.contains(&place) {
                continue;
            }
            let reference = from_project(path);
            let tree = if reference.starts_with("../../") {
                "SOURCE_ROOT"
            } else {
                "<absolute>"
            };
            let mut fields = vec![
                (
                    "name",
                    reference.rsplit('/').next().unwrap_or_default().into(),
                ),
                ("path", reference.as_str().into()),
                ("sourceTree", tree.into()),
            ];
            let is_catalog = crate::build::is_catalog(&place);
            if is_catalog {
                fields.push(("lastKnownFileType", "folder.assetcatalog".into()));
            } else if place.is_dir() {
                fields.push(("lastKnownFileType", "folder".into()));
            } else if let Some(kind) = super::filetype::detect(&reference, false) {
                fields.push(("lastKnownFileType", kind.into()));
            }
            seen.push(place);
            let file = objects.add(&format!("{target} {path}"), "PBXFileReference", fields);
            let build_file = objects.add(
                &format!("{target} {path} copy"),
                "PBXBuildFile",
                vec![("fileRef", file.as_str().into())],
            );
            if is_catalog {
                catalogs.push(build_file);
            } else {
                copies.push(build_file);
            }
            children.push(file);
        }
        groups.push(objects.add(
            &format!("{target} group"),
            "PBXGroup",
            vec![
                ("children", list(children)),
                ("path", bundle.product.as_str().into()),
                group(),
            ],
        ));
        let file_type = if bundle.is_extension {
            "wrapper.app-extension"
        } else {
            "wrapper.application"
        };
        let product = objects.add(
            &format!("{target} product"),
            "PBXFileReference",
            vec![
                ("explicitFileType", file_type.into()),
                ("includeInIndex", "0".into()),
                ("path", bundle.file().into()),
                ("sourceTree", "BUILT_PRODUCTS_DIR".into()),
            ],
        );
        products.push(product.clone());

        let compiled = objects.add(
            &format!("{target} empty.c build"),
            "PBXBuildFile",
            vec![("fileRef", source.into())],
        );
        let linked = objects.add(
            &format!("{target} package product"),
            "XCSwiftPackageProductDependency",
            vec![
                ("package", package.as_str().into()),
                ("productName", bundle.product.as_str().into()),
            ],
        );
        let link = objects.add(
            &format!("{target} package product build"),
            "PBXBuildFile",
            vec![("productRef", linked.as_str().into())],
        );
        let mut phases = Vec::new();
        let mut phase = |name: &str, isa: &str, files: Vec<String>, more: Vec<(&str, Node)>| {
            let mut fields = vec![
                ("buildActionMask", "2147483647".into()),
                ("files", list(files)),
                ("runOnlyForDeploymentPostprocessing", "0".into()),
            ];
            fields.extend(more);
            phases.push(objects.add(&format!("{target} {name}"), isa, fields));
        };
        phase("sources", "PBXSourcesBuildPhase", vec![compiled], vec![]);
        phase("frameworks", "PBXFrameworksBuildPhase", vec![link], vec![]);
        let copy = |name: &str, folder: &str| {
            vec![
                ("name", name.into()),
                ("dstPath", "".into()),
                ("dstSubfolderSpec", folder.into()),
            ]
        };
        if !copies.is_empty() {
            let more = copy("Copy Root Resources", "7");
            phase("resources", "PBXCopyFilesBuildPhase", copies, more);
        }
        // The phase that compiles them.
        if !catalogs.is_empty() {
            phase("catalogs", "PBXResourcesBuildPhase", catalogs, vec![]);
        }
        let extensions = || bundles.iter().filter(|b| b.is_extension);
        let is_app = !bundle.is_extension;
        if is_app && extensions().next().is_some() {
            let files = extensions()
                .map(|e| id(&format!("{} embed", e.target())))
                .collect();
            let more = copy("Embed App Extensions", "13");
            phase("extensions", "PBXCopyFilesBuildPhase", files, more);
        }
        let mut dependencies = Vec::new();
        if is_app {
            for extension in extensions() {
                let name = extension.target();
                objects.add(
                    &format!("{name} embed"),
                    "PBXBuildFile",
                    vec![
                        ("fileRef", id(&format!("{name} product")).into()),
                        (
                            "settings",
                            Node::Dict(Dict::from([(
                                "ATTRIBUTES".to_owned(),
                                list(["RemoveHeadersOnCopy"]),
                            )])),
                        ),
                    ],
                );
                let proxy = objects.add(
                    &format!("{name} proxy"),
                    "PBXContainerItemProxy",
                    vec![
                        ("containerPortal", id("project").into()),
                        ("proxyType", "1".into()),
                        ("remoteGlobalIDString", id(&format!("{name} target")).into()),
                        ("remoteInfo", name.as_str().into()),
                    ],
                );
                dependencies.push(objects.add(
                    &format!("{name} dependency"),
                    "PBXTargetDependency",
                    vec![
                        ("target", id(&format!("{name} target")).into()),
                        ("targetProxy", proxy.into()),
                    ],
                ));
            }
        }
        let configurations = objects.configurations(&target, &build_settings(bundle));
        let kind = if bundle.is_extension {
            "com.apple.product-type.app-extension"
        } else {
            "com.apple.product-type.application"
        };
        targets.push(objects.add(
            &format!("{target} target"),
            "PBXNativeTarget",
            vec![
                ("buildConfigurationList", configurations.into()),
                ("buildPhases", list(phases)),
                ("buildRules", list::<String>([])),
                ("dependencies", list(dependencies)),
                ("name", target.as_str().into()),
                ("packageProductDependencies", list([linked])),
                ("productName", bundle.product.as_str().into()),
                ("productReference", product.into()),
                ("productType", kind.into()),
            ],
        ));
    }
    let products = objects.add(
        "products group",
        "PBXGroup",
        vec![
            ("children", list(products)),
            ("name", "Products".into()),
            group(),
        ],
    );
    groups.push(products.clone());
    let main = objects.add(
        "main group",
        "PBXGroup",
        vec![("children", list(groups)), group()],
    );
    let settings: Dict = [
        ("SDKROOT", "iphoneos"),
        ("SUPPORTED_PLATFORMS", "iphoneos iphonesimulator"),
        ("IPHONEOS_DEPLOYMENT_TARGET", deployment_target),
        ("SWIFT_VERSION", "6.0"),
    ]
    .map(|(k, v)| (k.to_owned(), v.into()))
    .into();
    let configurations = objects.configurations("project", &settings);
    let root_object = objects.add(
        "project",
        "PBXProject",
        vec![
            (
                "attributes",
                Node::Dict(Dict::from([(
                    "BuildIndependentTargetsInParallel".to_owned(),
                    "1".into(),
                )])),
            ),
            ("buildConfigurationList", configurations.into()),
            ("developmentRegion", "en".into()),
            ("hasScannedForEncodings", "0".into()),
            ("knownRegions", list(["en", "Base"])),
            ("mainGroup", main.into()),
            ("packageReferences", list([package])),
            ("productRefGroup", products.into()),
            ("projectDirPath", "".into()),
            ("projectRoot", "".into()),
            ("targets", list(targets)),
        ],
    );
    Dict::from([
        ("archiveVersion".to_owned(), "1".into()),
        ("classes".to_owned(), Node::Dict(Dict::new())),
        // Xcode 15: the first with local package references.
        ("objectVersion".to_owned(), "60".into()),
        ("objects".to_owned(), Node::Dict(objects.0)),
        ("rootObject".to_owned(), root_object.into()),
    ])
}

fn scheme(app: &Bundle) -> String {
    let escape = |s: &str| quick_xml::escape::escape(s).into_owned();
    let reference = format!(
        "<BuildableReference BuildableIdentifier=\"primary\" BlueprintIdentifier=\"{}\" BuildableName=\"{}\" BlueprintName=\"{}\" ReferencedContainer=\"container:{}.xcodeproj\"/>",
        id(&format!("{} target", app.target())),
        escape(&app.file()),
        escape(&app.target()),
        escape(&app.product),
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.7">
   <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
      <BuildActionEntries>
         <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
            {reference}
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <LaunchAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" debugDocumentVersioning="YES" allowLocationSimulation="YES">
      <BuildableProductRunnable runnableDebuggingMode="0">
         {reference}
      </BuildableProductRunnable>
   </LaunchAction>
   <ProfileAction buildConfiguration="Release" shouldUseLaunchSchemeArgsEnv="YES" useCustomWorkingDirectory="NO" debugDocumentVersioning="YES">
      <BuildableProductRunnable runnableDebuggingMode="0">
         {reference}
      </BuildableProductRunnable>
   </ProfileAction>
   <AnalyzeAction buildConfiguration="Debug"/>
   <ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
</Scheme>
"#
    )
}

/// Writes the project and its workspace under `<root>/compote`; gives the workspace.
pub fn write(root: &Path, deployment_target: &str, bundles: &[Bundle]) -> Result<PathBuf> {
    let app = bundles.first().context("no app")?;
    let output = root.join("compote");
    let directory = output.join(".compote-tmp");
    for bundle in bundles {
        guard::plain_name("A product of the package", &bundle.product)?;
    }
    for path in [
        directory.join(format!("{}.xcodeproj", app.product)),
        output.join(format!("{}.xcworkspace", app.product)),
    ] {
        guard::output(root, &path, None)?;
    }
    for bundle in bundles {
        let sources = directory.join(&bundle.product);
        guard::output(root, &sources, None)?;
        std::fs::create_dir_all(&sources)?;
        write_if_changed(&sources.join("empty.c"), b"// leave this file empty\n")?;
        Value::Dictionary(bundle.info.clone()).to_file_xml(sources.join("Info.plist"))?;
    }
    let file = directory.join(format!("{}.xcodeproj", app.product));
    let schemes = file.join("xcshareddata/xcschemes");
    std::fs::create_dir_all(&schemes)?;
    let project = pbxproj::write(&project(root, deployment_target, bundles));
    write_if_changed(&file.join("project.pbxproj"), project.as_bytes())?;
    write_if_changed(
        &schemes.join(format!("{}.xcscheme", app.target())),
        scheme(app).as_bytes(),
    )?;
    let workspace = output.join(format!("{}.xcworkspace", app.product));
    std::fs::create_dir_all(&workspace)?;
    let contents = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Workspace version=\"1.0\">\n   <FileRef location=\"container:..\"/>\n   <FileRef location=\"group:.compote-tmp/{}.xcodeproj\"/>\n</Workspace>\n",
        quick_xml::escape::escape(&app.product)
    );
    write_if_changed(
        &workspace.join("contents.xcworkspacedata"),
        contents.as_bytes(),
    )?;
    Ok(workspace)
}
