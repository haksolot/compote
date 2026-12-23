//! An `.xcodeproj` read from its `project.pbxproj`: targets, their phases and the files in them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::filetype;
use super::pbxproj::{self, Dict, Node};
use super::settings::Settings;

/// Where a file of the project is.
#[derive(Debug, Clone, PartialEq)]
pub enum Location {
    File(PathBuf),
    /// The product of a target of this project, by the target's ID.
    Product(String),
    /// A product built by nothing this project knows: another project's, by file name.
    ProductNamed(String),
    /// The product of a target of another project: that project's file and the file name.
    Remote(PathBuf, String),
    /// Relative to the SDK.
    Sdk(String),
    /// A product of a Swift package.
    Package(String),
}

/// A file in a build phase.
#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub location: Location,
    pub name: String,
    pub file_type: String,
    /// The language of a localized file: `fr` for a file of `fr.lproj`.
    pub region: Option<String>,
    pub flags: String,
    /// `Weak`, `CodeSignOnCopy`, `RemoveHeadersOnCopy`, `Public`...
    pub attributes: Vec<String>,
}

impl Input {
    pub fn path(&self) -> Option<&Path> {
        match &self.location {
            Location::File(path) => Some(path),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PhaseKind {
    Sources,
    Headers,
    Frameworks,
    Resources,
    /// `dstSubfolderSpec` and `dstPath`.
    Copy {
        folder: String,
        path: String,
    },
    Script {
        shell: String,
        script: String,
        inputs: Vec<String>,
        outputs: Vec<String>,
    },
    /// A phase compote knows nothing of, by its isa.
    Other(String),
}

#[derive(Debug, Clone)]
pub struct Phase {
    pub id: String,
    pub name: String,
    pub kind: PhaseKind,
    /// Only when installing: `xcodebuild install`, an archive.
    pub install_only: bool,
    pub inputs: Vec<Input>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dependency {
    Target(String),
    /// Another project's file and the target's name.
    Remote(PathBuf, String),
}

#[derive(Debug, Clone)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub isa: String,
    pub product_type: String,
    /// File name of its product reference.
    pub product: Option<String>,
    pub phases: Vec<Phase>,
    pub build_rules: Vec<String>,
    pub dependencies: Vec<Dependency>,
    /// Products of Swift packages it uses.
    pub packages: Vec<PackageProduct>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackageProduct {
    pub name: String,
    /// The package it is from, when the project says.
    pub source: Option<PackageSource>,
}

/// A Swift package the project refers to.
#[derive(Debug, Clone, PartialEq)]
pub enum PackageSource {
    Local(PathBuf),
    /// URL and the Swift code of the requirement: `from: "1.0.0"`.
    Remote(String, String),
}

pub struct Project {
    /// The `.xcodeproj`.
    pub file: PathBuf,
    /// The directory paths are relative to: SRCROOT.
    pub root: PathBuf,
    objects: Dict,
    root_object: String,
    /// Where each file reference and group is, by ID.
    places: BTreeMap<String, PathBuf>,
}

fn text<'a>(object: &'a Dict, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Node::as_str)
}

fn strings<'a>(object: &'a Dict, key: &str) -> Vec<&'a str> {
    object
        .get(key)
        .and_then(Node::as_array)
        .into_iter()
        .flatten()
        .filter_map(Node::as_str)
        .collect()
}

/// `path` without `.` and `..`, so that two ways to a file are one.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

impl Project {
    pub fn load(file: &Path) -> Result<Self> {
        let file = normalize(&std::path::absolute(file)?);
        let path = file.join("project.pbxproj");
        if !path.is_file() {
            if file.join("project.xcproj").is_file() {
                bail!(
                    "{} is in Xcode's JSON project format (project.xcproj), which compote does not read yet. In Xcode, save the project in the project.pbxproj format.",
                    file.display()
                );
            }
            bail!("{} has no project.pbxproj", file.display());
        }
        let source = std::fs::read_to_string(&path)
            .with_context(|| format!("Could not read {}", path.display()))?;
        Self::parse(&file, &source).with_context(|| format!("Could not read {}", path.display()))
    }

    pub fn parse(file: &Path, source: &str) -> Result<Self> {
        let Node::Dict(mut top) = pbxproj::parse(source)? else {
            bail!("not a dictionary");
        };
        let root_object = text(&top, "rootObject")
            .context("no rootObject")?
            .to_owned();
        let Some(Node::Dict(objects)) = top.remove("objects") else {
            bail!("no objects");
        };
        let mut project = Self {
            file: file.to_owned(),
            root: file.parent().unwrap_or(Path::new(".")).to_owned(),
            objects,
            root_object,
            places: BTreeMap::new(),
        };
        let root = project.object(&project.root_object)?;
        let directory = text(root, "projectDirPath").unwrap_or_default();
        let base = normalize(&project.root.join(directory));
        let main_group = text(root, "mainGroup").context("no mainGroup")?.to_owned();
        project.root = base.clone();
        project.place(&main_group, &base, 0)?;
        Ok(project)
    }

    pub fn name(&self) -> String {
        let stem = self.file.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    }

    fn object(&self, id: &str) -> Result<&Dict> {
        self.objects
            .get(id)
            .and_then(Node::as_dict)
            .with_context(|| format!("object {id} is missing"))
    }

    fn isa(&self, id: &str) -> &str {
        self.object(id)
            .ok()
            .and_then(|o| text(o, "isa"))
            .unwrap_or_default()
    }

    /// Records where `id` and what it holds are, `parent` being its group's directory.
    fn place(&mut self, id: &str, parent: &Path, depth: usize) -> Result<()> {
        if depth > 200 {
            bail!("group {id} holds itself");
        }
        let object = self.object(id)?;
        let path = text(object, "path").unwrap_or_default();
        let place = match text(object, "sourceTree").unwrap_or("<group>") {
            "<absolute>" => PathBuf::from(path),
            "SOURCE_ROOT" => self.root.join(path),
            "<group>" => parent.join(path),
            // Not files of the project: told apart when they are used.
            _ => PathBuf::from(path),
        };
        let children: Vec<String> = strings(object, "children")
            .into_iter()
            .map(str::to_owned)
            .collect();
        let place = normalize(&place);
        for child in children {
            self.place(&child, &place, depth + 1)?;
        }
        self.places.insert(id.to_owned(), place);
        Ok(())
    }

    /// The directories of the headers in the project, where `#import "Name.h"` finds them from
    /// any source, as with Xcode's header maps.
    pub fn header_directories(&self) -> Result<BTreeSet<PathBuf>> {
        let mut out = BTreeSet::new();
        for (id, place) in &self.places {
            let mut add = |path: &Path| {
                let name = file_name(path);
                let is_header = filetype::detect(&name, false).is_some_and(|t| {
                    filetype::is_a(t, "sourcecode.c.h") || filetype::is_a(t, "sourcecode.cpp.h")
                });
                if is_header && let Some(parent) = path.parent() {
                    out.insert(parent.to_owned());
                }
            };
            match self.isa(id) {
                "PBXFileReference" => add(place),
                "PBXFileSystemSynchronizedRootGroup" => {
                    for member in members(place, self.object(id)?)? {
                        add(&place.join(member.path));
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn configuration_names(&self) -> Result<Vec<String>> {
        let list = text(self.object(&self.root_object)?, "buildConfigurationList")
            .context("the project has no configurations")?;
        strings(self.object(list)?, "buildConfigurations")
            .into_iter()
            .map(|id| {
                Ok(text(self.object(id)?, "name")
                    .unwrap_or_default()
                    .to_owned())
            })
            .collect()
    }

    /// Stacks on `settings` what the project, or its target `owner`, sets in a configuration.
    pub fn stack_settings(
        &self,
        owner: Option<&str>,
        configuration: &str,
        settings: &mut Settings,
    ) -> Result<()> {
        let owner = self.object(owner.unwrap_or(&self.root_object))?;
        let Some(list) = text(owner, "buildConfigurationList") else {
            return Ok(());
        };
        for id in strings(self.object(list)?, "buildConfigurations") {
            let object = self.object(id)?;
            if text(object, "name") != Some(configuration) {
                continue;
            }
            if let Some(reference) = text(object, "baseConfigurationReference") {
                let path = self
                    .places
                    .get(reference)
                    .with_context(|| format!("xcconfig file {reference} is missing"))?;
                settings.assign_xcconfig(path)?;
            } else if let Some(anchor) = text(object, "baseConfigurationReferenceAnchor") {
                // An xcconfig in a synchronized folder.
                let path = self
                    .places
                    .get(anchor)
                    .with_context(|| format!("folder {anchor} is missing"))?
                    .join(text(object, "baseConfigurationReferenceRelativePath").unwrap_or(""));
                settings.assign_xcconfig(&path)?;
            }
            if let Some(table) = object.get("buildSettings").and_then(Node::as_dict) {
                settings.assign_all(table)?;
            }
            return Ok(());
        }
        bail!(
            "no build configuration named '{configuration}': the project has {}",
            self.configuration_names()?.join(", ")
        )
    }

    pub fn packages(&self) -> Result<Vec<PackageSource>> {
        let mut out = Vec::new();
        for id in strings(self.object(&self.root_object)?, "packageReferences") {
            out.push(self.package(id)?);
        }
        // A local package can also be a plain folder in the navigator.
        for (id, path) in &self.places {
            if self.isa(id) == "PBXFileReference" && path.join("Package.swift").is_file() {
                let local = PackageSource::Local(path.clone());
                if !out.contains(&local) {
                    out.push(local);
                }
            }
        }
        Ok(out)
    }

    fn package(&self, id: &str) -> Result<PackageSource> {
        let object = self.object(id)?;
        Ok(match text(object, "isa") {
            Some("XCLocalSwiftPackageReference") => {
                let path = text(object, "relativePath").context("a package has no path")?;
                PackageSource::Local(normalize(&self.root.join(path)))
            }
            Some("XCRemoteSwiftPackageReference") => {
                let url = text(object, "repositoryURL").context("a package has no URL")?;
                let requirement = object
                    .get("requirement")
                    .and_then(Node::as_dict)
                    .with_context(|| format!("package {url} has no version requirement"))?;
                PackageSource::Remote(url.to_owned(), requirement_code(url, requirement)?)
            }
            other => bail!("unknown kind of package: {}", other.unwrap_or("none")),
        })
    }

    pub fn targets(&self) -> Result<Vec<Target>> {
        strings(self.object(&self.root_object)?, "targets")
            .into_iter()
            .map(|id| {
                self.target(id)
                    .with_context(|| format!("target {}", self.target_name(id)))
            })
            .collect()
    }

    fn target_name(&self, id: &str) -> String {
        self.object(id)
            .ok()
            .and_then(|o| text(o, "name"))
            .unwrap_or(id)
            .to_owned()
    }

    fn target(&self, id: &str) -> Result<Target> {
        let object = self.object(id)?;
        let mut phases = strings(object, "buildPhases")
            .into_iter()
            .map(|phase| self.phase(phase))
            .collect::<Result<Vec<_>>>()?;
        let product_type = text(object, "productType").unwrap_or_default();
        self.add_synchronized_folders(id, object, &mut phases)?;
        let mut dependencies = Vec::new();
        for dependency in strings(object, "dependencies") {
            let dependency = self.object(dependency)?;
            if !for_ios(dependency) {
                continue;
            }
            if let Some(target) = text(dependency, "target") {
                dependencies.push(Dependency::Target(target.to_owned()));
            } else if let Some(proxy) = text(dependency, "targetProxy") {
                let proxy = self.object(proxy)?;
                let portal = text(proxy, "containerPortal").unwrap_or_default();
                let remote = text(proxy, "remoteInfo").unwrap_or_default().to_owned();
                let file = self
                    .places
                    .get(portal)
                    .with_context(|| format!("the project of target {remote} is missing"))?;
                dependencies.push(Dependency::Remote(file.clone(), remote));
            }
            // A `productRef` is a package product, listed below.
        }
        let packages = strings(object, "packageProductDependencies")
            .into_iter()
            .map(|p| {
                let object = self.object(p)?;
                let name = text(object, "productName").context("a package product has no name")?;
                Ok(PackageProduct {
                    name: name.to_owned(),
                    source: match text(object, "package") {
                        Some(id) => Some(self.package(id)?),
                        None => None,
                    },
                })
            })
            .collect::<Result<_>>()?;
        Ok(Target {
            id: id.to_owned(),
            name: self.target_name(id),
            isa: text(object, "isa").unwrap_or_default().to_owned(),
            product_type: product_type.to_owned(),
            product: text(object, "productReference")
                .and_then(|r| self.object(r).ok())
                .and_then(|r| text(r, "path"))
                .map(str::to_owned),
            phases,
            build_rules: strings(object, "buildRules")
                .into_iter()
                .map(|rule| {
                    let rule = self.object(rule)?;
                    let name = text(rule, "name")
                        .or_else(|| text(rule, "filePatterns"))
                        .or_else(|| text(rule, "fileType"));
                    Ok(name.unwrap_or("unnamed").to_owned())
                })
                .collect::<Result<_>>()?,
            dependencies,
            packages,
        })
    }

    fn phase(&self, id: &str) -> Result<Phase> {
        let object = self.object(id)?;
        let isa = text(object, "isa").unwrap_or_default();
        let get = |key: &str| text(object, key).unwrap_or_default().to_owned();
        let list = |key: &str| {
            strings(object, key)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let (kind, default_name) = match isa {
            "PBXSourcesBuildPhase" => (PhaseKind::Sources, "Sources"),
            "PBXHeadersBuildPhase" => (PhaseKind::Headers, "Headers"),
            "PBXFrameworksBuildPhase" => (PhaseKind::Frameworks, "Frameworks"),
            "PBXResourcesBuildPhase" => (PhaseKind::Resources, "Resources"),
            "PBXCopyFilesBuildPhase" => (
                PhaseKind::Copy {
                    folder: get("dstSubfolderSpec"),
                    path: get("dstPath"),
                },
                "Copy Files",
            ),
            "PBXShellScriptBuildPhase" => (
                PhaseKind::Script {
                    shell: get("shellPath"),
                    script: get("shellScript"),
                    inputs: list("inputPaths"),
                    outputs: list("outputPaths"),
                },
                "Run Script",
            ),
            other => (PhaseKind::Other(other.to_owned()), other),
        };
        let mut inputs = Vec::new();
        for file in strings(object, "files") {
            // Xcode leaves references to deleted files behind, and ignores them.
            if let Ok(file) = self.object(file) {
                self.build_file(file, &mut inputs)?;
            }
        }
        Ok(Phase {
            id: id.to_owned(),
            name: text(object, "name").unwrap_or(default_name).to_owned(),
            kind,
            install_only: text(object, "runOnlyForDeploymentPostprocessing") == Some("1"),
            inputs,
        })
    }

    fn build_file(&self, file: &Dict, inputs: &mut Vec<Input>) -> Result<()> {
        if !for_ios(file) {
            return Ok(());
        }
        let settings = file.get("settings").and_then(Node::as_dict);
        let mut input = Input {
            location: Location::Package(String::new()),
            name: String::new(),
            file_type: String::new(),
            region: None,
            flags: settings
                .and_then(|s| text(s, "COMPILER_FLAGS"))
                .unwrap_or_default()
                .to_owned(),
            attributes: settings
                .map(|s| strings(s, "ATTRIBUTES"))
                .unwrap_or_default()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        };
        if let Some(product) = text(file, "productRef") {
            let product = text(self.object(product)?, "productName").unwrap_or_default();
            input.name = product.to_owned();
            input.location = Location::Package(product.to_owned());
            inputs.push(input);
            return Ok(());
        }
        let Some(reference) = text(file, "fileRef") else {
            return Ok(());
        };
        let Ok(object) = self.object(reference) else {
            return Ok(());
        };
        if text(object, "isa") == Some("PBXVariantGroup") {
            for child in strings(object, "children") {
                let mut input = input.clone();
                self.fill(child, &mut input)?;
                inputs.push(input);
            }
            return Ok(());
        }
        self.fill(reference, &mut input)?;
        inputs.push(input);
        Ok(())
    }

    /// Completes `input` with the file `reference` is.
    fn fill(&self, reference: &str, input: &mut Input) -> Result<()> {
        let object = self.object(reference)?;
        let path = text(object, "path").unwrap_or_default();
        input.name = file_name(Path::new(path));
        let explicit =
            text(object, "explicitFileType").or_else(|| text(object, "lastKnownFileType"));
        if text(object, "isa") == Some("PBXReferenceProxy") {
            let proxy = self.object(text(object, "remoteRef").unwrap_or_default())?;
            let portal = text(proxy, "containerPortal").unwrap_or_default();
            let file = self.places.get(portal).context("a project is missing")?;
            input.location = Location::Remote(file.clone(), input.name.clone());
            input.file_type = text(object, "fileType").unwrap_or("file").to_owned();
            return Ok(());
        }
        let place = &self.places.get(reference);
        input.location = match text(object, "sourceTree").unwrap_or("<group>") {
            "BUILT_PRODUCTS_DIR" => self.product(reference, path)?,
            "SDKROOT" | "DEVELOPER_DIR" => Location::Sdk(path.to_owned()),
            "<group>" | "SOURCE_ROOT" | "<absolute>" => Location::File(
                place
                    .with_context(|| format!("{path} is in no group of the project"))?
                    .clone(),
            ),
            other => bail!("{path} is relative to {other}, a place compote does not know"),
        };
        let is_directory = input.path().is_some_and(Path::is_dir);
        input.file_type = match text(object, "isa") {
            Some("XCVersionGroup") => text(object, "versionGroupType").or(explicit),
            _ => explicit,
        }
        .or_else(|| filetype::detect(&input.name, is_directory))
        .unwrap_or("file")
        .to_owned();
        input.region = input.path().and_then(region);
        Ok(())
    }

    /// The target whose product `reference` is.
    fn product(&self, reference: &str, path: &str) -> Result<Location> {
        for id in strings(self.object(&self.root_object)?, "targets") {
            if text(self.object(id)?, "productReference") == Some(reference) {
                return Ok(Location::Product(id.to_owned()));
            }
        }
        Ok(Location::ProductNamed(file_name(Path::new(path))))
    }

    /// Adds the files of the folders Xcode keeps in step with the disk to the target's phases,
    /// in the phase Xcode puts each type in.
    fn add_synchronized_folders(
        &self,
        target_id: &str,
        target: &Dict,
        phases: &mut [Phase],
    ) -> Result<()> {
        let own = strings(target, "fileSystemSynchronizedGroups");
        for (id, object) in &self.objects {
            let Some(object) = object.as_dict() else {
                continue;
            };
            if text(object, "isa") != Some("PBXFileSystemSynchronizedRootGroup") {
                continue;
            }
            let Some(directory) = self.places.get(id) else {
                continue;
            };
            let belongs = own.contains(&id.as_str());
            let exceptions = strings(object, "exceptions")
                .into_iter()
                .map(|e| self.object(e))
                .collect::<Result<Vec<_>>>()?;
            let of_target: Vec<&Dict> = exceptions
                .iter()
                .copied()
                .filter(|e| text(e, "target") == Some(target_id))
                .collect();
            let of_phases: Vec<&Dict> = exceptions
                .iter()
                .copied()
                .filter(|e| {
                    let phase = text(e, "buildPhase").unwrap_or_default();
                    phases.iter().any(|p| p.id == phase)
                })
                .collect();
            if !belongs && of_target.is_empty() && of_phases.is_empty() {
                continue;
            }
            let listed: BTreeSet<&str> = of_target
                .iter()
                .flat_map(|e| strings(e, "membershipExceptions"))
                .collect();
            for member in members(directory, object)? {
                let names = |list: &BTreeSet<&str>| list.contains(member.path.as_str());
                let mut input = Input {
                    location: Location::File(directory.join(&member.path)),
                    name: file_name(Path::new(&member.path)),
                    file_type: member.file_type.clone(),
                    region: region(&directory.join(&member.path)),
                    flags: String::new(),
                    attributes: Vec::new(),
                };
                let mut wanted = belongs != names(&listed);
                for exception in &of_target {
                    if let Some(flags) = by_path(exception, "additionalCompilerFlagsByRelativePath")
                        .and_then(|t| text(t, &member.path))
                    {
                        input.flags = flags.to_owned();
                    }
                    input.attributes.extend(attributes(exception, &member.path));
                    wanted &= path_is_for_ios(exception, &member.path);
                }
                if wanted && let Some(index) = implicit_phase(&input.file_type, phases) {
                    phases[index].inputs.push(input.clone());
                }
                for exception in &of_phases {
                    let list = strings(exception, "membershipExceptions");
                    if !list.contains(&member.path.as_str())
                        || !path_is_for_ios(exception, &member.path)
                    {
                        continue;
                    }
                    let phase = text(exception, "buildPhase").unwrap_or_default();
                    if let Some(phase) = phases.iter_mut().find(|p| p.id == phase) {
                        let mut input = input.clone();
                        input.attributes = attributes(exception, &member.path);
                        phase.inputs.push(input);
                    }
                }
            }
        }
        Ok(())
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// `fr` for a file in `fr.lproj`.
fn region(path: &Path) -> Option<String> {
    let folder = file_name(path.parent()?);
    folder.strip_suffix(".lproj").map(str::to_owned)
}

fn requirement_code(url: &str, requirement: &Dict) -> Result<String> {
    let get = |key: &str| {
        text(requirement, key)
            .filter(|v| !v.contains(['"', '\\', '\n']))
            .with_context(|| format!("package {url}: its requirement has no {key}"))
    };
    Ok(match text(requirement, "kind").unwrap_or_default() {
        "upToNextMajorVersion" => format!(".upToNextMajor(from: \"{}\")", get("minimumVersion")?),
        "upToNextMinorVersion" => format!(".upToNextMinor(from: \"{}\")", get("minimumVersion")?),
        "exactVersion" => format!(".exact(\"{}\")", get("version")?),
        "versionRange" => format!(
            "\"{}\"..<\"{}\"",
            get("minimumVersion")?,
            get("maximumVersion")?
        ),
        "branch" => format!(".branch(\"{}\")", get("branch")?),
        "revision" => format!(".revision(\"{}\")", get("revision")?),
        other => bail!("package {url}: unknown version requirement '{other}'"),
    })
}

/// Whether the platform filters of a build file or dependency let iOS through.
fn for_ios(object: &Dict) -> bool {
    let filters = match text(object, "platformFilter") {
        Some(one) => vec![one],
        None => strings(object, "platformFilters"),
    };
    filters.is_empty() || filters.contains(&"ios")
}

fn by_path<'a>(exception: &'a Dict, key: &str) -> Option<&'a Dict> {
    exception.get(key).and_then(Node::as_dict)
}

fn path_is_for_ios(exception: &Dict, path: &str) -> bool {
    by_path(exception, "platformFiltersByRelativePath")
        .filter(|table| table.contains_key(path))
        .is_none_or(|table| strings(table, path).contains(&"ios"))
}

fn attributes(exception: &Dict, path: &str) -> Vec<String> {
    let mut out: Vec<String> = by_path(exception, "attributesByRelativePath")
        .map(|table| strings(table, path))
        .unwrap_or_default()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for (key, attribute) in [("publicHeaders", "Public"), ("privateHeaders", "Private")] {
        if strings(exception, key).contains(&path) {
            out.push(attribute.to_owned());
        }
    }
    out
}

struct Member {
    /// Relative to the synchronized folder, with `/`.
    path: String,
    file_type: String,
}

/// The files of a synchronized folder, as Xcode lists them: hidden and backup files left out,
/// folders entered unless their type, or the project, makes them one file.
fn members(directory: &Path, folder: &Dict) -> Result<Vec<Member>> {
    let types = folder.get("explicitFileTypes").and_then(Node::as_dict);
    let opaque = strings(folder, "explicitFolders");
    let mut out = Vec::new();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        let here = directory.join(&relative);
        if !here.is_dir() {
            continue;
        }
        let mut entries = std::fs::read_dir(&here)
            .with_context(|| format!("Could not read {}", here.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.ends_with('~') {
                continue;
            }
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if path.split('/').count() > 100 {
                bail!("{} holds itself", here.display());
            }
            let is_directory = entry.path().is_dir();
            let explicit = types.and_then(|t| text(t, &path));
            let mut file_type = explicit.or_else(|| filetype::detect(&name, is_directory));
            if is_directory && file_type.is_none() {
                if entry.path().join("Package.swift").is_file() {
                    // Its sources are the package's own.
                    file_type = Some("wrapper");
                } else if opaque.contains(&path.as_str()) {
                    file_type = Some("folder");
                } else {
                    pending.push(path);
                    continue;
                }
            }
            out.push(Member {
                path,
                file_type: file_type.unwrap_or("file").to_owned(),
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The phase a file joins by its type: rules of the Swift implementation
/// (XcodeSynchronizedFolder+Routing.swift), measured there against `xcodebuild -dumpPIF`.
fn implicit_phase(file_type: &str, phases: &[Phase]) -> Option<usize> {
    const HEADERS: &[&str] = &["sourcecode.c.h", "sourcecode.cpp.h", "text.apinotes"];
    const REZ: &[&str] = &["sourcecode.rez", "archive.rsrc"];
    const SCRIPTS: &[&str] = &["sourcecode.applescript", "sourcecode.scpt"];
    const FRAMEWORKS: &[&str] = &[
        "wrapper.framework",
        "wrapper.xcframework",
        "archive.ar",
        "compiled.mach-o.dylib",
        "compiled.mach-o.objfile",
        "sourcecode.text-based-dylib-definition",
        "archive.jar",
        "archive.war",
        "archive.ear",
    ];
    const SOURCES: &[&str] = &[
        "sourcecode",
        "text.xml.ibArchivingDescription",
        "text.xml.ibCodingDescription",
        "folder.mlpackage",
        "folder.documentationcatalog",
        "file.referenceobject",
        "folder.fmadapter",
        "folder.mlasset",
        "folder.aimodel",
    ];
    const NOT_SOURCES: &[&str] = &[
        "sourcecode.scpt",
        "sourcecode.glsl",
        "sourcecode.javascript",
        "sourcecode.typescript",
        "net.daringfireball.markdown",
        "sourcecode.module-map",
        "sourcecode.text-based-dylib-definition",
    ];
    const RESOURCES: &[&str] = &[
        "sourcecode.glsl",
        "sourcecode.javascript",
        "net.daringfireball.markdown",
    ];
    const NOWHERE: &[&str] = &[
        "file.playground",
        "sourcecode.module-map",
        "sourcecode.text-based-dylib-definition",
        "text.plist.entitlements",
    ];
    let ancestry = filetype::ancestry(file_type);
    if ancestry
        .iter()
        .any(|t| matches!(*t, "wrapper.pb-project" | "file.swiftpm-manifest"))
    {
        return None;
    }
    // The most specific type a list names decides.
    let accepts = |includes: &[&str], excludes: &[&[&str]], everything: bool| {
        for t in &ancestry {
            if excludes.iter().any(|list| list.contains(t)) {
                return false;
            }
            if includes.contains(t) {
                return true;
            }
        }
        everything
    };
    for (index, phase) in phases.iter().enumerate() {
        let takes = match &phase.kind {
            PhaseKind::Sources => accepts(SOURCES, &[HEADERS, REZ, NOT_SOURCES], false),
            PhaseKind::Headers => accepts(HEADERS, &[], false),
            PhaseKind::Frameworks => accepts(FRAMEWORKS, &[], false),
            PhaseKind::Resources => accepts(
                RESOURCES,
                &[SOURCES, HEADERS, FRAMEWORKS, REZ, SCRIPTS, NOWHERE],
                true,
            ),
            _ => false,
        };
        if takes {
            return Some(index);
        }
    }
    // Copy Files collects files only in a target that does nothing else but run scripts.
    let copy = phases
        .iter()
        .position(|p| matches!(p.kind, PhaseKind::Copy { .. }))
        .filter(|index| {
            phases
                .iter()
                .enumerate()
                .all(|(i, p)| i == *index || matches!(p.kind, PhaseKind::Script { .. }))
        });
    if copy.is_some() {
        return copy;
    }
    let fallback = [
        "archive.rsrc",
        "archive.metal-library",
        "file.intentdefinition",
    ];
    if ancestry.iter().any(|t| fallback.contains(t)) {
        return phases.iter().position(|p| p.kind == PhaseKind::Resources);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(kind: PhaseKind) -> Phase {
        Phase {
            id: String::new(),
            name: String::new(),
            kind,
            install_only: false,
            inputs: Vec::new(),
        }
    }

    /// The table of XcodeSynchronizedFolderTests.routesImplicitMembersLikeXcode.
    #[test]
    fn routes_files_to_phases_like_xcode() {
        for (file_type, layout, expected) in [
            ("text.plist.entitlements", "SR", None),
            ("text.plist.entitlements", "C", Some('C')),
            ("sourcecode.module-map", "HSFR", None),
            ("file.playground", "SR", None),
            ("sourcecode.typescript", "SR", None),
            ("net.daringfireball.markdown", "SR", Some('R')),
            ("sourcecode.javascript", "SR", Some('R')),
            ("text.apinotes", "SR", None),
            ("text.apinotes", "HSFR", Some('H')),
            ("sourcecode.text-based-dylib-definition", "HSFR", Some('F')),
            ("sourcecode.text-based-dylib-definition", "SR", None),
            ("file.intentdefinition", "SR", Some('S')),
            ("file.intentdefinition", "R", Some('R')),
            ("archive.ppob", "R", Some('R')),
            ("archive.ppob", "S", None),
            ("wrapper.xcdatamodeld", "SR", Some('S')),
            ("sourcecode.swift", "R", None),
            ("sourcecode.swift", "RS", Some('S')),
            ("sourcecode.swift", "CX", Some('C')),
            ("sourcecode.swift", "CCX", None),
            ("sourcecode.swift", "CR", None),
            ("image.png", "CR", Some('R')),
            ("image.png", "S", None),
            ("wrapper.pb-project", "C", None),
        ] {
            let phases: Vec<Phase> = layout
                .chars()
                .map(|c| {
                    phase(match c {
                        'S' => PhaseKind::Sources,
                        'H' => PhaseKind::Headers,
                        'F' => PhaseKind::Frameworks,
                        'R' => PhaseKind::Resources,
                        'C' => PhaseKind::Copy {
                            folder: "7".into(),
                            path: String::new(),
                        },
                        _ => PhaseKind::Script {
                            shell: "/bin/sh".into(),
                            script: String::new(),
                            inputs: Vec::new(),
                            outputs: Vec::new(),
                        },
                    })
                })
                .collect();
            let found = implicit_phase(file_type, &phases).and_then(|i| layout.chars().nth(i));
            assert_eq!(found, expected, "{file_type} in {layout}");
        }
    }

    const SYNCHRONIZED: &str = r#"{
        objects = {
            P = {isa = PBXProject; buildConfigurationList = L; mainGroup = G; targets = (T, E);
                 packageReferences = (R1, R2); };
            L = {isa = XCConfigurationList; buildConfigurations = (C); };
            C = {isa = XCBuildConfiguration; name = Debug; buildSettings = {A = project; }; };
            G = {isa = PBXGroup; children = (S, GP); sourceTree = "<group>"; };
            GP = {isa = PBXGroup; children = (PR); name = Products; sourceTree = "<group>"; };
            PR = {isa = PBXFileReference; explicitFileType = "wrapper.app-extension"; path = Ext.appex; sourceTree = BUILT_PRODUCTS_DIR; };
            S = {isa = PBXFileSystemSynchronizedRootGroup; path = App; sourceTree = "<group>";
                 exceptions = (X1, X2, X3); explicitFolders = (Web); };
            X1 = {isa = PBXFileSystemSynchronizedBuildFileExceptionSet; target = T;
                  membershipExceptions = (Info.plist, "Ext/Widget.swift");
                  additionalCompilerFlagsByRelativePath = {"Sub/b.m" = "-DB"; }; };
            X2 = {isa = PBXFileSystemSynchronizedBuildFileExceptionSet; target = E;
                  membershipExceptions = ("Ext/Widget.swift"); };
            X3 = {isa = PBXFileSystemSynchronizedGroupBuildPhaseMembershipExceptionSet; buildPhase = TC;
                  membershipExceptions = (data.json); };
            T = {isa = PBXNativeTarget; name = App; productType = "com.apple.product-type.application";
                 buildPhases = (TS, TR, TC, TE); fileSystemSynchronizedGroups = (S); dependencies = (D); };
            TS = {isa = PBXSourcesBuildPhase; files = (GONE); };
            TR = {isa = PBXResourcesBuildPhase; files = (); };
            TC = {isa = PBXCopyFilesBuildPhase; dstPath = extra; dstSubfolderSpec = 7; files = (); };
            TE = {isa = PBXCopyFilesBuildPhase; dstPath = ""; dstSubfolderSpec = 13; files = (F1, F2); };
            F1 = {isa = PBXBuildFile; fileRef = PR; settings = {ATTRIBUTES = (RemoveHeadersOnCopy, ); }; };
            F2 = {isa = PBXBuildFile; fileRef = PR; platformFilter = maccatalyst; };
            D = {isa = PBXTargetDependency; target = E; };
            E = {isa = PBXNativeTarget; name = Ext; productReference = PR; buildPhases = (ES); };
            ES = {isa = PBXSourcesBuildPhase; files = (); };
            R1 = {isa = XCLocalSwiftPackageReference; relativePath = ../Kit; };
            R2 = {isa = XCRemoteSwiftPackageReference; repositoryURL = "https://example.com/a.git";
                  requirement = {kind = upToNextMajorVersion; minimumVersion = 1.2.3; }; };
        };
        rootObject = P;
    }"#;

    #[test]
    fn synchronized_folders_follow_the_disk_and_their_exceptions() {
        let dir = tempfile::tempdir().unwrap();
        let root = normalize(&std::path::absolute(dir.path()).unwrap());
        for file in [
            "App/a.swift",
            "App/Info.plist",
            "App/data.json",
            "App/Sub/b.m",
            "App/Sub/b.h",
            "App/Ext/Widget.swift",
            "App/Web/index.swift",
            "App/fr.lproj/Localizable.strings",
            "App/.hidden.swift",
            "App/old.swift~",
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let project = Project::parse(&root.join("App.xcodeproj"), SYNCHRONIZED).unwrap();
        let targets = project.targets().unwrap();
        let names = |phase: &Phase| {
            let mut names: Vec<_> = phase.inputs.iter().map(|i| i.name.clone()).collect();
            names.sort();
            names
        };
        let app = &targets[0];
        assert_eq!(names(&app.phases[0]), ["a.swift", "b.m"]);
        assert_eq!(
            names(&app.phases[1]),
            ["Localizable.strings", "Web", "data.json"]
        );
        assert_eq!(names(&app.phases[2]), ["data.json"]);
        assert_eq!(names(&targets[1].phases[0]), ["Widget.swift"]);
        let b = app.phases[0]
            .inputs
            .iter()
            .find(|i| i.name == "b.m")
            .unwrap();
        assert_eq!(b.flags, "-DB");
        let strings = &app.phases[1].inputs;
        let localized = strings.iter().find(|i| i.region.is_some()).unwrap();
        assert_eq!(localized.region.as_deref(), Some("fr"));
        // The macCatalyst-only file is not iOS's.
        assert_eq!(app.phases[3].inputs.len(), 1);
        assert_eq!(
            app.phases[3].inputs[0].location,
            Location::Product("E".into())
        );
        assert_eq!(app.dependencies, [Dependency::Target("E".into())]);
        assert_eq!(
            project.packages().unwrap(),
            [
                PackageSource::Local(root.parent().unwrap().join("Kit")),
                PackageSource::Remote(
                    "https://example.com/a.git".into(),
                    ".upToNextMajor(from: \"1.2.3\")".into()
                )
            ]
        );
        assert_eq!(project.configuration_names().unwrap(), ["Debug"]);
    }
}
