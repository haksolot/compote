//! What to build: the app of a project or workspace, the targets it needs in order, their
//! build settings, and what stops the build before it starts.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::project::{Dependency, Input, Location, PhaseKind, Project, Target, normalize};
use super::settings::{Scope, Settings};
use super::{Scripts, filetype, scheme};
use crate::build::assets::Catalog;
use crate::build::guard;
use crate::build::sdk::{self, DarwinSdk};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    Extension,
    Framework,
    StaticLibrary,
    /// A folder of resources, with no code.
    Bundle,
    /// Builds nothing itself: its dependencies and scripts.
    Aggregate,
}

impl Kind {
    pub fn is_bundle(self) -> bool {
        !matches!(self, Kind::StaticLibrary | Kind::Aggregate)
    }
}

/// A target to build.
pub struct Unit {
    pub target: Target,
    pub kind: Kind,
    pub settings: Settings,
    /// File name of what it builds: `App.app`.
    pub product: String,
    /// Units it needs, by index.
    pub dependencies: Vec<usize>,
    pub project: usize,
}

pub struct Plan {
    pub projects: Vec<Project>,
    /// In build order.
    pub units: Vec<Unit>,
    /// Index of the app.
    pub app: usize,
}

/// Directories builds write to.
pub struct Layout {
    pub products: PathBuf,
    pub intermediates: PathBuf,
}

pub struct Request<'a> {
    pub container: &'a Path,
    pub scheme: Option<&'a str>,
    pub configuration: &'a str,
    pub arch: &'a str,
    pub scripts: Option<Scripts>,
    pub sdk: &'a DarwinSdk,
    pub layout: &'a Layout,
}

type Id = (usize, String);

struct Planner<'a> {
    request: &'a Request<'a>,
    projects: Vec<Project>,
    /// The targets of each project.
    targets: Vec<Vec<Target>>,
    units: Vec<Unit>,
    ids: Vec<Id>,
    /// Targets being visited, to tell a cycle.
    visiting: Vec<Id>,
}

pub fn plan(request: &Request) -> Result<Plan> {
    let container = normalize(&std::path::absolute(request.container)?);
    let is_workspace = container.extension().is_some_and(|e| e == "xcworkspace");
    let files = if is_workspace {
        scheme::workspace_projects(&container)?
    } else {
        vec![container.clone()]
    };
    let mut planner = Planner {
        request,
        projects: Vec::new(),
        targets: Vec::new(),
        units: Vec::new(),
        ids: Vec::new(),
        visiting: Vec::new(),
    };
    for file in &files {
        planner.project(file)?;
    }
    if planner.projects.is_empty() {
        bail!("Xcode workspace contains no projects.");
    }

    let mut containers = vec![container];
    containers.extend(files);
    let (roots, app) = match request.scheme {
        Some(name) => planner.scheme_targets(&scheme::find(name, &containers)?)?,
        None => {
            let app = planner.only_app(&planner.all(), || {
                format!(
                    "in the Xcode project or workspace. Select an application with --scheme or 'scheme' in compote.yml{}",
                    match scheme::names(&containers).as_slice() {
                        [] => String::new(),
                        names => format!(": {}", names.join(", ")),
                    }
                )
            })?;
            (vec![app.clone()], app)
        }
    };
    for root in &roots {
        planner.visit(root)?;
    }
    let Some(app) = planner.ids.iter().position(|id| *id == app) else {
        bail!(
            "Scheme '{}' does not build its runnable application for running.",
            request.scheme.unwrap_or_default()
        );
    };
    let plan = Plan {
        projects: planner.projects,
        units: planner.units,
        app,
    };
    plan.check(request)?;
    Ok(plan)
}

impl Planner<'_> {
    /// The index of the project at `file`, read the first time.
    fn project(&mut self, file: &Path) -> Result<usize> {
        let file = normalize(file);
        if let Some(index) = self.projects.iter().position(|p| p.file == file) {
            return Ok(index);
        }
        let project = Project::load(&file)?;
        self.targets.push(
            project
                .targets()
                .with_context(|| format!("Could not read {}", file.display()))?,
        );
        self.projects.push(project);
        Ok(self.projects.len() - 1)
    }

    fn all(&self) -> Vec<Id> {
        let ids = |(p, targets): (usize, &Vec<Target>)| {
            targets
                .iter()
                .map(move |t| (p, t.id.clone()))
                .collect::<Vec<_>>()
        };
        self.targets.iter().enumerate().flat_map(ids).collect()
    }

    fn target(&self, id: &Id) -> Result<&Target> {
        self.targets[id.0]
            .iter()
            .find(|t| t.id == id.1)
            .with_context(|| format!("{} has no target {}", self.projects[id.0].name(), id.1))
    }

    fn only_app(&self, ids: &[Id], place: impl Fn() -> String) -> Result<Id> {
        let apps: Vec<&Id> = ids
            .iter()
            .filter(|id| {
                self.target(id)
                    .is_ok_and(|t| t.product_type == "com.apple.product-type.application")
            })
            .collect();
        match apps.as_slice() {
            [app] => Ok((*app).clone()),
            _ => bail!(
                "Expected one application target, found {} {}.",
                apps.len(),
                place()
            ),
        }
    }

    fn scheme_targets(&mut self, scheme: &scheme::Scheme) -> Result<(Vec<Id>, Id)> {
        let mut find = |reference: &scheme::Reference| -> Result<Id> {
            let index = self.project(&reference.project)?;
            let found = self.targets[index]
                .iter()
                .find(|t| t.id == reference.id)
                .or_else(|| {
                    self.targets[index]
                        .iter()
                        .find(|t| t.name == reference.name)
                });
            Ok((
                index,
                found
                    .with_context(|| {
                        format!(
                            "Scheme '{}' names the target '{}', which {} does not have.",
                            scheme.name,
                            reference.name,
                            reference.project.display()
                        )
                    })?
                    .id
                    .clone(),
            ))
        };
        let targets = scheme
            .targets
            .iter()
            .map(&mut find)
            .collect::<Result<Vec<_>>>()?;
        let runnable = scheme.runnable.as_ref().map(&mut find).transpose()?;
        if targets.is_empty() {
            bail!(
                "Scheme '{}' has no targets enabled for running.",
                scheme.name
            );
        }
        let candidates = runnable.map_or_else(|| targets.clone(), |r| vec![r]);
        let app = self.only_app(&candidates, || format!("in scheme '{}'", scheme.name))?;
        Ok((targets, app))
    }

    /// The target that builds the product named `name`, in any project.
    fn producer(&self, name: &str) -> Option<Id> {
        self.targets.iter().enumerate().find_map(|(p, targets)| {
            let target = targets.iter().find(|t| {
                let product = t.product.as_deref().unwrap_or_default();
                Path::new(product).file_name().is_some_and(|n| n == name)
            })?;
            Some((p, target.id.clone()))
        })
    }

    fn visit(&mut self, id: &Id) -> Result<usize> {
        if let Some(index) = self.ids.iter().position(|i| i == id) {
            return Ok(index);
        }
        let mut target = self.target(id)?.clone();
        if self.visiting.contains(id) {
            bail!("Target {} depends on itself.", target.name);
        }
        self.visiting.push(id.clone());

        let mut needed: Vec<Id> = Vec::new();
        for dependency in &target.dependencies {
            needed.push(match dependency {
                Dependency::Target(other) => (id.0, other.clone()),
                Dependency::Remote(file, name) => {
                    let index = self.project(file)?;
                    let found = self.targets[index].iter().find(|t| t.name == *name);
                    let found = found.with_context(|| {
                        format!("{} has no target {name}", self.projects[index].name())
                    })?;
                    (index, found.id.clone())
                }
            });
        }
        // Products it links or embeds, whether or not it says it depends on their targets.
        for phase in &mut target.phases {
            for input in &mut phase.inputs {
                let found = match &input.location {
                    Location::Product(other) => Some((id.0, other.clone())),
                    Location::ProductNamed(name) => self.producer(name),
                    Location::Remote(file, name) => {
                        self.project(file)?;
                        self.producer(name)
                    }
                    _ => None,
                };
                if let Some(found) = found {
                    input.location = Location::Product(found.1.clone());
                    needed.push(found);
                } else if let Location::ProductNamed(name) | Location::Remote(_, name) =
                    &input.location
                {
                    bail!(
                        "Target {} uses {name}, which no target of the project or workspace builds.",
                        target.name
                    );
                }
            }
        }
        let mut dependencies = Vec::new();
        for other in needed {
            let index = self.visit(&other)?;
            if !dependencies.contains(&index) {
                dependencies.push(index);
            }
        }

        self.visiting.pop();
        let unit = self.unit(id.0, target, dependencies)?;
        self.units.push(unit);
        self.ids.push(id.clone());
        Ok(self.units.len() - 1)
    }

    fn unit(&self, project: usize, target: Target, dependencies: Vec<usize>) -> Result<Unit> {
        let kind = kind(&target)?;
        let settings = self
            .settings(&self.projects[project], &target, kind)
            .with_context(|| format!("target {}", target.name))?;
        let product = settings.string(match kind {
            Kind::StaticLibrary => "EXECUTABLE_NAME",
            _ => "WRAPPER_NAME",
        });
        if kind != Kind::Aggregate {
            check_names(&target, kind, &settings)?;
        }
        Ok(Unit {
            target,
            kind,
            settings,
            product,
            dependencies,
            project,
        })
    }

    fn settings(&self, project: &Project, target: &Target, kind: Kind) -> Result<Settings> {
        let request = self.request;
        let sdk = request.sdk;
        let mut s = Settings::new(Scope {
            sdk: sdk.canonical_name.clone(),
            arch: request.arch.to_owned(),
            configuration: request.configuration.to_owned(),
        });
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let version = sdk.canonical_name.trim_start_matches("iphoneos");
        let temporary = request
            .layout
            .intermediates
            .join(guard::directory_name(&project.name()))
            .join(guard::directory_name(&target.name));
        for (name, value) in [
            ("ACTION", "build".to_owned()),
            ("ARCHS", request.arch.to_owned()),
            ("BUILT_PRODUCTS_DIR", path(&request.layout.products)),
            ("CONFIGURATION", request.configuration.to_owned()),
            (
                "CONFIGURATION_BUILD_DIR",
                "$(BUILT_PRODUCTS_DIR)".to_owned(),
            ),
            ("CURRENT_ARCH", request.arch.to_owned()),
            ("DERIVED_FILE_DIR", path(&temporary.join("DerivedSources"))),
            ("DEVELOPER_DIR", path(&sdk.developer_dir)),
            ("EFFECTIVE_PLATFORM_NAME", "-iphoneos".to_owned()),
            ("OBJROOT", path(&request.layout.intermediates)),
            ("PLATFORM_NAME", "iphoneos".to_owned()),
            ("PROJECT_DIR", path(&project.root)),
            ("PROJECT_FILE_PATH", path(&project.file)),
            ("PROJECT_NAME", project.name()),
            ("SDK_NAME", sdk.canonical_name.clone()),
            ("SDK_VERSION", version.to_owned()),
            ("SOURCE_ROOT", path(&project.root)),
            ("SRCROOT", path(&project.root)),
            ("SYMROOT", path(&request.layout.products)),
            ("TARGET_BUILD_DIR", "$(BUILT_PRODUCTS_DIR)".to_owned()),
            ("TARGET_NAME", target.name.clone()),
            ("TARGET_TEMP_DIR", path(&temporary)),
            ("TARGETNAME", target.name.clone()),
            // Keys the platform's AdditionalInfo refers to.
            (
                "DEPLOYMENT_TARGET_SETTING_NAME",
                "IPHONEOS_DEPLOYMENT_TARGET".to_owned(),
            ),
            ("GCC_VERSION", sdk::GCC_VERSION.to_owned()),
            ("PLATFORM_PRODUCT_BUILD_VERSION", sdk.platform_build.clone()),
            ("SDK_PRODUCT_BUILD_VERSION", sdk.sdk_build.clone()),
            (
                "XCODE_PRODUCT_BUILD_VERSION",
                sdk::XCODE_PRODUCT_BUILD_VERSION.to_owned(),
            ),
            ("XCODE_VERSION_ACTUAL", sdk::XCODE_VERSION_ACTUAL.to_owned()),
            // Defaults of Xcode's.
            ("CONTENTS_FOLDER_PATH", "$(WRAPPER_NAME)".to_owned()),
            ("DEVELOPMENT_LANGUAGE", "en".to_owned()),
            ("EXECUTABLE_FOLDER_PATH", "$(WRAPPER_NAME)".to_owned()),
            (
                "EXECUTABLE_NAME",
                "$(EXECUTABLE_PREFIX)$(PRODUCT_NAME)$(EXECUTABLE_SUFFIX)".to_owned(),
            ),
            (
                "EXECUTABLE_PATH",
                "$(EXECUTABLE_FOLDER_PATH)/$(EXECUTABLE_NAME)".to_owned(),
            ),
            (
                "EXTENSIONS_FOLDER_PATH",
                "$(WRAPPER_NAME)/Extensions".to_owned(),
            ),
            (
                "FRAMEWORKS_FOLDER_PATH",
                "$(WRAPPER_NAME)/Frameworks".to_owned(),
            ),
            ("FULL_PRODUCT_NAME", "$(WRAPPER_NAME)".to_owned()),
            ("GCC_C_LANGUAGE_STANDARD", "compiler-default".to_owned()),
            (METAL_LIBRARY, "default".to_owned()),
            ("GCC_OPTIMIZATION_LEVEL", "s".to_owned()),
            ("INFOPLIST_PATH", "$(WRAPPER_NAME)/Info.plist".to_owned()),
            ("IPHONEOS_DEPLOYMENT_TARGET", version.to_owned()),
            (
                "LOCALIZED_RESOURCES_FOLDER_PATH",
                "$(WRAPPER_NAME)".to_owned(),
            ),
            ("PLUGINS_FOLDER_PATH", "$(WRAPPER_NAME)/PlugIns".to_owned()),
            (
                "PRODUCT_MODULE_NAME",
                "$(PRODUCT_NAME:c99extidentifier)".to_owned(),
            ),
            ("PRODUCT_NAME", "$(TARGET_NAME)".to_owned()),
            ("SDKROOT", "iphoneos".to_owned()),
            ("SUPPORTED_PLATFORMS", "$(SDKROOT)".to_owned()),
            ("SWIFT_OPTIMIZATION_LEVEL", "-O".to_owned()),
            ("TARGETED_DEVICE_FAMILY", "1".to_owned()),
            (
                "UNLOCALIZED_RESOURCES_FOLDER_PATH",
                "$(WRAPPER_NAME)".to_owned(),
            ),
            (
                "WRAPPER_NAME",
                "$(PRODUCT_NAME)$(WRAPPER_SUFFIX)".to_owned(),
            ),
            ("WRAPPER_SUFFIX", "$(WRAPPER_EXTENSION:default=)".to_owned()),
        ] {
            s.set(name, value);
        }
        let wrapper = |s: &mut Settings, extension: &str, package: &str| {
            s.set("WRAPPER_EXTENSION", extension);
            s.set("WRAPPER_SUFFIX", ".$(WRAPPER_EXTENSION)");
            s.set("PRODUCT_BUNDLE_PACKAGE_TYPE", package);
        };
        match kind {
            Kind::App => wrapper(&mut s, "app", "APPL"),
            Kind::Extension => {
                wrapper(&mut s, "appex", "XPC!");
                s.set("APPLICATION_EXTENSION_API_ONLY", "YES");
            }
            Kind::Framework => {
                wrapper(&mut s, "framework", "FMWK");
                s.set("DEFINES_MODULE", "NO");
                s.set("DYLIB_INSTALL_NAME_BASE", "@rpath");
                s.set(
                    "LD_DYLIB_INSTALL_NAME",
                    "$(DYLIB_INSTALL_NAME_BASE:default=@rpath)/$(EXECUTABLE_PATH)",
                );
            }
            Kind::Bundle => wrapper(&mut s, "bundle", "BNDL"),
            Kind::StaticLibrary => {
                s.set("EXECUTABLE_PREFIX", "lib");
                s.set("EXECUTABLE_SUFFIX", ".a");
                s.set("FULL_PRODUCT_NAME", "$(EXECUTABLE_NAME)");
            }
            Kind::Aggregate => {}
        }

        project.stack_settings(None, request.configuration, &mut s)?;
        project.stack_settings(Some(&target.id), request.configuration, &mut s)?;
        // Read before SDKROOT becomes a path.
        let platforms = s.list("SUPPORTED_PLATFORMS");
        let root = s.string("SDKROOT");
        if !platforms.iter().any(|p| p.starts_with("iphoneos")) && !root.starts_with("iphoneos") {
            let platform = platforms.first().map_or(root.as_str(), String::as_str);
            bail!(
                "it is built for {platform}, not for iOS. compote builds the iOS targets of Xcode projects: choose a scheme without this target."
            );
        }
        s.set("SDKROOT", path(&sdk.sdk_dir));
        // Where compote writes is not the project's to say.
        let products = path(&request.layout.products);
        for name in [
            "BUILT_PRODUCTS_DIR",
            "CONFIGURATION_BUILD_DIR",
            "SYMROOT",
            "TARGET_BUILD_DIR",
        ] {
            s.set(name, products.clone());
        }
        s.set("OBJROOT", path(&request.layout.intermediates));
        s.set("TARGET_TEMP_DIR", path(&temporary));
        s.set("DERIVED_FILE_DIR", path(&temporary.join("DerivedSources")));
        Ok(s)
    }
}

/// The name of the shader library of a target, without its extension.
pub const METAL_LIBRARY: &str = "METAL_LIBRARY_FILE_BASE";

/// Refuses the names that become files unless each is one plain file name.
fn check_names(target: &Target, kind: Kind, settings: &Settings) -> Result<()> {
    let mut names = vec!["PRODUCT_NAME"];
    if kind.is_bundle() {
        names.push("WRAPPER_NAME");
    }
    if !settings.string(METAL_LIBRARY).is_empty() {
        names.push(METAL_LIBRARY);
    }
    if kind != Kind::Bundle {
        names.extend(["EXECUTABLE_NAME", "PRODUCT_MODULE_NAME"]);
        if !settings
            .string("SWIFT_OBJC_INTERFACE_HEADER_NAME")
            .is_empty()
        {
            names.push("SWIFT_OBJC_INTERFACE_HEADER_NAME");
        }
    }
    for name in names {
        let what = format!("Target {}: the build setting {name}", target.name);
        guard::plain_name(&what, &settings.string(name))?;
    }
    // The app is moved to compote/, beside what else is there: only over another app.
    let wrapper = settings.string("WRAPPER_NAME");
    if kind == Kind::App && !wrapper.ends_with(".app") {
        bail!(
            "Target {}: the build setting WRAPPER_NAME is '{wrapper}', and an app's must end with .app.",
            target.name
        );
    }
    Ok(())
}

fn kind(target: &Target) -> Result<Kind> {
    let name = &target.name;
    match target.isa.as_str() {
        "PBXAggregateTarget" => return Ok(Kind::Aggregate),
        "PBXNativeTarget" => {}
        _ => bail!(
            "Target {name} runs an external build tool, which compote does not. Choose a scheme without it."
        ),
    }
    let product = target
        .product_type
        .strip_prefix("com.apple.product-type.")
        .unwrap_or(&target.product_type);
    Ok(match product {
        "application" => Kind::App,
        "app-extension" | "extensionkit-extension" => Kind::Extension,
        "framework" => Kind::Framework,
        "library.static" => Kind::StaticLibrary,
        "bundle" => Kind::Bundle,
        other => {
            let what = match other {
                o if o.contains("watch") => "a watch app",
                "bundle.unit-test" | "bundle.ui-testing" => "a test bundle",
                "application.on-demand-install-capable" => "an App Clip",
                o if o.contains("messages") => "an iMessage app or sticker pack",
                "framework.static" => "a static framework",
                o => o,
            };
            bail!(
                "Target {name} is {what} ({}), which compote does not build from Xcode projects yet. Remove it from the app's dependencies, or choose a scheme without it.",
                target.product_type
            )
        }
    })
}

/// File types copied as they are would not work: what makes them, and what to do.
fn unsupported(file_type: &str) -> Option<&'static str> {
    Some(match file_type {
        "file.storyboard" | "file.xib" => {
            "storyboards and xibs are compiled by Xcode's ibtool, which has no equivalent here: write the screen in SwiftUI or in code, and for a launch screen use the build setting INFOPLIST_KEY_UILaunchScreen_Generation = YES"
        }
        "wrapper.xcdatamodeld" | "wrapper.xcdatamodel" => {
            "Core Data models are compiled by Xcode's momc: build the NSManagedObjectModel in code, or use SwiftData"
        }
        "wrapper.xcmappingmodel" => "Core Data mapping models are compiled by Xcode's mapc",
        "file.mlmodel" | "folder.mlpackage" | "folder.mlasset" | "folder.aimodel" => {
            "Core ML models are compiled by Xcode's coremlc: compile it on a Mac and add the .mlmodelc folder"
        }
        "text.json.xcstrings" => {
            "string catalogs are not compiled yet: use Localizable.strings files in .lproj folders"
        }
        "file.intentdefinition" => {
            "SiriKit intent definitions are compiled by Xcode's intentbuilderc"
        }
        "folder.iconcomposer.icon" => "Icon Composer icons are compiled by Xcode's actool",
        "folder.stickers" => "sticker packs are compiled by Xcode's actool",
        "folder.skatlas" => "texture atlases are compiled by Xcode's TextureAtlas",
        "folder.rkassets" => "Reality Composer content is compiled by Xcode's realitytool",
        "wrapper.scnassets" => "SceneKit assets are compiled by Xcode's scntool",
        "file.referenceobject" => "reference objects are compiled by Xcode",
        _ => return None,
    })
}

pub const METAL: &str = "sourcecode.metal";

/// The kinds of source compote compiles to objects.
pub fn is_compiled(file_type: &str) -> bool {
    file_type == "sourcecode.swift"
        || matches!(
            file_type,
            "sourcecode.c.c"
                | "sourcecode.c.objc"
                | "sourcecode.cpp.cpp"
                | "sourcecode.cpp.objcpp"
                | "sourcecode.asm"
        )
}

/// The Metal sources of a target.
pub fn shaders(unit: &Unit) -> impl Iterator<Item = &Input> {
    unit.target
        .phases
        .iter()
        .filter(|p| p.kind == PhaseKind::Sources && !p.install_only)
        .flat_map(|p| &p.inputs)
        .filter(|i| i.file_type == METAL)
}

impl Plan {
    /// The name of a shader to compile, when there is one.
    pub fn first_shader(&self) -> Option<String> {
        self.units
            .iter()
            .filter(|u| u.kind.is_bundle())
            .flat_map(shaders)
            .map(|i| i.name.clone())
            .next()
    }

    /// Stops, with everything found at once, when a target holds what compote can't build.
    fn check(&self, request: &Request) -> Result<()> {
        let mut problems: Vec<String> = Vec::new();
        for unit in &self.units {
            let name = &unit.target.name;
            for rule in &unit.target.build_rules {
                problems.push(format!(
                    "{name}: the custom build rule '{rule}' is not supported: remove it, or make its outputs beforehand and add them to the target"
                ));
            }
            for phase in &unit.target.phases {
                match &phase.kind {
                    PhaseKind::Other(isa) => {
                        problems.push(format!("{name}: build phase {isa} is not supported"));
                    }
                    PhaseKind::Script { .. }
                        if request.scripts.is_none() && !phase.install_only =>
                    {
                        problems.push(format!(
                            "{name}: the script phase '{}' runs commands of the project on this computer: read it, then pass --scripts run to run it or --scripts skip to build without it",
                            phase.name
                        ));
                    }
                    _ => {}
                }
                for input in &phase.inputs {
                    if let Some(path) = input.path()
                        && let Err(error) = guard::plain_name("a file of the project", &input.name)
                    {
                        problems.push(format!("{name}: {}: {error}", path.display()));
                        continue;
                    }
                    if input.path().is_some_and(|p| !p.exists()) {
                        problems.push(format!(
                            "{name}: {} is in the project but not on the disk",
                            input.path().unwrap_or(Path::new("")).display()
                        ));
                        continue;
                    }
                    let resource = phase.kind == PhaseKind::Resources;
                    let source = phase.kind == PhaseKind::Sources;
                    if !resource && !source {
                        continue;
                    }
                    if input.file_type == "folder.assetcatalog" {
                        // What it holds that can't be compiled, before anything is built.
                        if let Some(path) = input.path()
                            && let Err(error) = Catalog::load(path)
                        {
                            problems.push(format!("{name}: {error:#}"));
                        }
                    } else if resource && input.file_type == METAL {
                        problems.push(format!(
                            "{name}: {} is a Metal shader in the Copy Bundle Resources phase: move it to Compile Sources",
                            input.name
                        ));
                    } else if let Some(why) = unsupported(&input.file_type) {
                        problems.push(format!("{name}: {}: {why}", input.name));
                    } else if source
                        && !is_compiled(&input.file_type)
                        && input.file_type != METAL
                        && !filetype::is_a(&input.file_type, "sourcecode.c.h")
                        && !filetype::is_a(&input.file_type, "sourcecode.cpp.h")
                        // Documentation is built by another action of Xcode's.
                        && input.file_type != "folder.documentationcatalog"
                    {
                        problems.push(format!(
                            "{name}: {} ({}) is in the Compile Sources phase and compote has no compiler for it",
                            input.name, input.file_type
                        ));
                    }
                }
            }
        }
        problems.dedup();
        if problems.is_empty() {
            return Ok(());
        }
        bail!(
            "compote can't build this Xcode project as it is:\n  - {}",
            problems.join("\n  - ")
        )
    }
}
