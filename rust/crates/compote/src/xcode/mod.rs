//! Xcode projects and workspaces, built without Xcode: compote reads the project itself and
//! runs the Swift toolchain on its targets (ADR-9a85).

mod compile;
mod filetype;
mod flags;
pub mod generate;
#[cfg(test)]
mod hostile;
mod info;
mod packages;
mod pbxproj;
mod plan;
mod project;
mod scheme;
mod settings;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;

use crate::build::sdk::DarwinSdk;
use crate::build::{BuildResult, guard, sign_ad_hoc};
use compile::Builder;
pub(crate) use compile::{is_current, jobs, quoted, unix};
use plan::{Kind, Layout, Plan};

/// What to do with the script phases of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scripts {
    /// Run them, with a shell of this computer
    Run,
    /// Build without them
    Skip,
}

pub struct Options<'a> {
    pub scheme: Option<&'a str>,
    pub release: bool,
    pub verbose: bool,
    pub scripts: Option<Scripts>,
    pub triple: &'a str,
}

/// The one workspace, else the one project, of a directory.
pub fn find(directory: &Path) -> Result<Option<PathBuf>> {
    for (extension, what) in [("xcworkspace", "workspaces"), ("xcodeproj", "projects")] {
        let mut found: Vec<PathBuf> = std::fs::read_dir(directory)?
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == extension))
            .collect();
        found.sort();
        match found.as_slice() {
            [] => {}
            [only] => return Ok(Some(only.clone())),
            _ => bail!(
                "Found multiple Xcode {what} in this directory. Choose one with 'project' in compote.yml."
            ),
        }
    }
    Ok(None)
}

/// A planned build, whose directories are ready.
struct Prepared {
    plan: Plan,
    layout: Layout,
    /// `compote/.compote-tmp/xcode/<configuration>`.
    directory: PathBuf,
    arch: String,
}

/// Plans the build, then removes the bundles of the last one: they are made again each time,
/// and what is compiled stays.
fn prepare(root: &Path, container: &Path, options: &Options, sdk: &DarwinSdk) -> Result<Prepared> {
    let arch = options.triple.split('-').next().unwrap_or("arm64");
    let configuration = if options.release { "Release" } else { "Debug" };
    let directory = root
        .join("compote")
        .join(".compote-tmp")
        .join("xcode")
        .join(configuration);
    let layout = Layout {
        products: directory.join("Products"),
        intermediates: directory.join("Intermediates"),
    };
    let plan = plan::plan(&plan::Request {
        container,
        scheme: options.scheme,
        configuration,
        arch,
        scripts: options.scripts,
        sdk,
        layout: &layout,
    })?;
    for unit in &plan.units {
        let ignored = flags::ignored(&unit.settings);
        if !ignored.is_empty() {
            println!(
                "warning: {}: these build settings have no effect here: {}",
                unit.target.name,
                ignored.join(", ")
            );
        }
    }
    warn_not_embedded(&plan);

    // The project may have brought a compote/ of its own.
    let swiftpm = directory.join("Packages/.build");
    guard::output(root, &directory, Some(&swiftpm))?;
    std::fs::create_dir_all(&layout.products)?;
    std::fs::create_dir_all(&layout.intermediates)?;
    for unit in plan.units.iter().filter(|u| u.kind.is_bundle()) {
        guard::remove_directory(&layout.products, &layout.products.join(&unit.product))?;
    }
    Ok(Prepared {
        plan,
        layout,
        directory,
        arch: arch.to_owned(),
    })
}

/// Builds the app of `container` into `<root>/compote/<Product>.app`.
pub fn build(root: &Path, container: &Path, options: &Options) -> Result<BuildResult> {
    let sdk = DarwinSdk::installed()?;
    let Prepared {
        plan,
        layout,
        directory,
        arch,
    } = prepare(root, container, options, &sdk)?;

    // Compiling the SDK's modules takes minutes: once for every project.
    let module_cache = compote_anisette::compote_cache_directory()
        .context("Could not find compote's cache directory")?
        .join("ModuleCache");
    std::fs::create_dir_all(&module_cache)?;
    if std::fs::read_dir(&module_cache)?.next().is_none() {
        println!("The first build compiles the SDK's modules, which takes several minutes.");
    }

    let metal = match plan.first_shader() {
        Some(shader) => Some(crate::metal::required(&shader)?),
        None => None,
    };
    let swift = crate::toolchain::resolve();
    let packages = packages::build(
        &plan,
        &packages::Request {
            swift: &swift,
            sdk: &sdk,
            container,
            directory: &directory.join("Packages"),
            module_cache: &module_cache,
            triple: options.triple,
            release: options.release,
            verbose: options.verbose,
        },
    )?;
    let builder = Builder {
        plan: &plan,
        swift: &swift,
        sdk: &sdk,
        packages: &packages,
        layout: &layout,
        module_cache: &module_cache,
        metal: metal.as_ref(),
        arch: &arch,
        scripts: options.scripts,
        verbose: options.verbose,
    };
    for index in 0..plan.units.len() {
        builder.build(index)?;
    }

    let app = &plan.units[plan.app];
    let built = layout.products.join(&app.product);
    let output = root.join("compote").join(&app.product);
    guard::remove_directory(&root.join("compote"), &output)?;
    crate::build::copy_recursively(&built, &output)?;
    sign(&plan, &output, &directory)?;
    let info = plist::Value::from_file(output.join("Info.plist"))?;
    let bundle_id = info
        .as_dictionary()
        .and_then(|d| d.get("CFBundleIdentifier"))
        .and_then(plist::Value::as_string)
        .unwrap_or_default()
        .to_owned();
    Ok(BuildResult {
        app: output,
        bundle_id,
    })
}

/// A framework an app links and does not have makes it crash when it starts.
fn warn_not_embedded(plan: &Plan) {
    let mut embedded = Vec::new();
    for unit in &plan.units {
        for phase in &unit.target.phases {
            if matches!(phase.kind, project::PhaseKind::Copy { .. }) {
                embedded.extend(phase.inputs.iter().map(|i| i.name.as_str()));
            }
        }
    }
    for unit in plan.units.iter().filter(|u| u.kind == Kind::Framework) {
        let reference = unit.target.product.as_deref().unwrap_or(&unit.product);
        if !embedded.contains(&reference) {
            println!(
                "warning: no target embeds {}: the app will not start without it. Set it to 'Embed & Sign' in Xcode.",
                unit.product
            );
        }
    }
}

/// Signs the app ad hoc, what is inside it first.
fn sign(plan: &Plan, app: &Path, temporary: &Path) -> Result<()> {
    let mut bundles = Vec::new();
    nested_code(app, &mut bundles)?;
    bundles.push(app.to_owned());
    for bundle in &bundles {
        let name = bundle.file_name().unwrap_or_default().to_string_lossy();
        let entitlements = plan
            .units
            .iter()
            .find(|u| u.product == name && matches!(u.kind, Kind::App | Kind::Extension))
            .map(|u| (u, u.settings.string("CODE_SIGN_ENTITLEMENTS")))
            .filter(|(_, path)| !path.is_empty());
        let file = match entitlements {
            Some((unit, path)) => {
                let path = flags::from_root(&unit.settings, &path);
                let value = plist::Value::from_file(&path)
                    .with_context(|| format!("Could not read {path} (CODE_SIGN_ENTITLEMENTS)"))?;
                let file = temporary.join(format!("{name}.entitlements"));
                guard::inside(temporary, &file)?;
                info::expand(value, &unit.settings).to_file_xml(&file)?;
                Some(file)
            }
            None => None,
        };
        sign_ad_hoc(bundle, file.as_deref())?;
    }
    Ok(())
}

/// Frameworks, extensions and libraries in a bundle, the deepest first.
fn nested_code(directory: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)?
        .map(|e| Ok(e?.path()))
        .collect::<Result<_>>()?;
    entries.sort();
    for path in entries {
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        if path.is_dir() {
            nested_code(&path, out)?;
        }
        if matches!(&*extension, "framework" | "appex" | "app") && path.is_dir()
            || extension == "dylib"
        {
            out.push(path);
        }
    }
    Ok(())
}
