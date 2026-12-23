//! Builds one target: its headers, sources, link, resources, copies and scripts.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde_json::json;

use super::flags::{self, Language};
use super::packages::Packages;
use super::plan::{self, Kind, Layout, Plan, Unit, is_compiled};
use super::project::{Input, Location, Phase, PhaseKind, normalize};
use super::settings::is_yes;
use super::{Scripts, info};
use crate::build::assets::{self, Catalog};
use crate::build::sdk::{DarwinSdk, write_if_changed};
use crate::build::{copy_recursively, guard, infoplist, set_executable};
use crate::metal::{Metal, compile as shaders};
use crate::toolchain::Swift;

pub struct Builder<'a> {
    pub plan: &'a Plan,
    pub swift: &'a Swift,
    pub sdk: &'a DarwinSdk,
    pub packages: &'a Packages,
    pub layout: &'a Layout,
    pub module_cache: &'a Path,
    /// There when a target has shaders.
    pub metal: Option<&'a Metal>,
    pub arch: &'a str,
    pub scripts: Option<Scripts>,
    pub verbose: bool,
}

/// lld prints this for every iOS link.
const LLD_PLATFORM_WARNING: &str = "does not support linking for platform iOS";

impl Builder<'_> {
    pub fn build(&self, index: usize) -> Result<()> {
        let unit = &self.plan.units[index];
        let phases: Vec<&Phase> = unit
            .target
            .phases
            .iter()
            .filter(|p| !p.install_only)
            .collect();
        let mut state = State {
            wrapper: self.layout.products.join(&unit.product),
            written: BTreeSet::new(),
        };
        self.guard(&self.derived(unit))?;
        self.guard(&state.wrapper)?;
        std::fs::create_dir_all(self.derived(unit))?;
        let catalogs = self.catalogs(unit, &phases)?;
        if unit.kind.is_bundle() {
            std::fs::create_dir_all(&state.wrapper)?;
            let assets = self.compile_catalogs(unit, &catalogs)?;
            state.written.extend(assets.write(&state.wrapper)?);
            self.write_info(unit, &state.wrapper, &assets)?;
        }
        self.shaders(unit, &mut state)?;
        let symbols = self.asset_symbols(unit, &catalogs)?;
        self.headers(unit, &phases, &state)?;

        // Phases in their order; the link once everything it takes has been built.
        let binary = phases
            .iter()
            .rposition(|p| matches!(p.kind, PhaseKind::Sources | PhaseKind::Frameworks));
        let mut objects = Vec::new();
        for (at, phase) in phases.iter().enumerate() {
            match &phase.kind {
                PhaseKind::Resources => self.resources(unit, phase, &mut state)?,
                PhaseKind::Copy { folder, path } => {
                    self.copy(unit, phase, folder, path, &mut state)?;
                }
                PhaseKind::Script { .. } => self.script(unit, phase)?,
                PhaseKind::Sources => {
                    objects.extend(self.sources(unit, phase, symbols.as_deref())?);
                }
                _ => {}
            }
            if Some(at) == binary {
                self.binary(index, &phases, &objects, &state)?;
            }
        }
        let needs_code = matches!(unit.kind, Kind::App | Kind::Extension | Kind::Framework);
        if needs_code && !state.wrapper.join(self.executable(unit)).is_file() {
            bail!("Target {} has no source files to build.", unit.target.name);
        }
        Ok(())
    }

    /// Checked before writing or removing where a name of the project leads.
    fn guard(&self, path: &Path) -> Result<()> {
        let zone = if path.starts_with(&self.layout.intermediates) {
            &self.layout.intermediates
        } else {
            &self.layout.products
        };
        guard::inside(zone, path)
    }

    fn temporary(&self, unit: &Unit) -> PathBuf {
        PathBuf::from(unit.settings.string("TARGET_TEMP_DIR"))
    }

    fn derived(&self, unit: &Unit) -> PathBuf {
        PathBuf::from(unit.settings.string("DERIVED_FILE_DIR"))
    }

    fn executable(&self, unit: &Unit) -> String {
        unit.settings.string("EXECUTABLE_NAME")
    }

    fn module(&self, unit: &Unit) -> String {
        unit.settings.string("PRODUCT_MODULE_NAME")
    }

    fn target_triple(&self, unit: &Unit) -> String {
        format!(
            "{}-apple-ios{}",
            self.arch,
            unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET")
        )
    }

    // MARK: Asset catalogs

    fn catalogs(&self, unit: &Unit, phases: &[&Phase]) -> Result<Vec<Catalog>> {
        let mut paths: Vec<&Path> = Vec::new();
        for phase in phases {
            if !matches!(phase.kind, PhaseKind::Resources | PhaseKind::Sources) {
                continue;
            }
            for input in &phase.inputs {
                if input.file_type == "folder.assetcatalog"
                    && let Some(path) = input.path()
                    && !paths.contains(&path)
                {
                    paths.push(path);
                }
            }
        }
        if !paths.is_empty() && !unit.kind.is_bundle() {
            println!(
                "warning: {}: a static library has no resources: add its asset catalogs to the app too.",
                unit.target.name
            );
        }
        paths.into_iter().map(Catalog::load).collect()
    }

    fn compile_catalogs(&self, unit: &Unit, catalogs: &[Catalog]) -> Result<assets::Compiled> {
        if catalogs.is_empty() {
            return Ok(assets::Compiled::default());
        }
        let setting = |name: &str| {
            Some(
                unit.settings
                    .string(&format!("ASSETCATALOG_COMPILER_{name}")),
            )
            .filter(|v| !v.is_empty())
        };
        // Only an app has an icon on the home screen.
        let icon = setting("APPICON_NAME").filter(|_| unit.kind == Kind::App);
        let alternate_icons = if icon.is_none() {
            Vec::new()
        } else if unit
            .settings
            .bool("ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS")
        {
            assets::icon_names(catalogs)
        } else {
            unit.settings
                .list("ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES")
        };
        let colors = [
            ("NSAccentColorName", "GLOBAL_ACCENT_COLOR_NAME"),
            (
                "NSWidgetBackgroundColorName",
                "WIDGET_BACKGROUND_COLOR_NAME",
            ),
        ];
        assets::compile(
            catalogs,
            &assets::Options {
                deployment_target: &unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET"),
                icon: icon.as_deref(),
                alternate_icons,
                colors: colors
                    .into_iter()
                    .filter_map(|(key, name)| Some((key, setting(name)?)))
                    .collect(),
            },
        )
        .with_context(|| {
            format!(
                "Could not compile the asset catalogs of {}",
                unit.target.name
            )
        })
    }

    /// Writes the source that gives assets a name in Swift; gives its path.
    fn asset_symbols(&self, unit: &Unit, catalogs: &[Catalog]) -> Result<Option<PathBuf>> {
        let on = |name: &str| {
            let value = unit
                .settings
                .string(&format!("ASSETCATALOG_COMPILER_GENERATE_{name}"));
            value.is_empty() || is_yes(&value)
        };
        if !unit.kind.is_bundle() || !on("ASSET_SYMBOLS") {
            return Ok(None);
        }
        let target = unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET");
        let major = target.split('.').next().and_then(|v| v.parse::<u32>().ok());
        let options = assets::symbols::Options {
            extensions: on("SWIFT_ASSET_SYMBOL_EXTENSIONS"),
            backwards: major.is_some_and(|v| v < 17),
        };
        let Some(source) = assets::symbols::swift(catalogs, &options) else {
            return Ok(None);
        };
        let path = self.derived(unit).join("GeneratedAssetSymbols.swift");
        write_if_changed(&path, source.as_bytes())?;
        Ok(Some(path))
    }

    fn write_info(&self, unit: &Unit, wrapper: &Path, assets: &assets::Compiled) -> Result<()> {
        let settings = &unit.settings;
        if settings.string("INFOPLIST_FILE").is_empty() && !settings.bool("GENERATE_INFOPLIST_FILE")
        {
            if unit.kind == Kind::Bundle {
                return Ok(());
            }
            bail!(
                "Target {} has no Info.plist: set GENERATE_INFOPLIST_FILE = YES or INFOPLIST_FILE in its build settings.",
                unit.target.name
            );
        }
        let mut plist = info::generate(settings, self.sdk, unit.kind == Kind::App)?;
        assets.merge_info(&mut plist);
        if unit.kind == Kind::App && !plist.contains_key("CFBundleIdentifier") {
            bail!(
                "Target {} has no bundle identifier: set PRODUCT_BUNDLE_IDENTIFIER in its build settings.",
                unit.target.name
            );
        }
        if unit.kind == Kind::App {
            std::fs::write(wrapper.join("PkgInfo"), infoplist::pkg_info(&plist))?;
        }
        plist::Value::Dictionary(plist).to_file_binary(wrapper.join("Info.plist"))?;
        Ok(())
    }

    // MARK: Metal

    /// Compiles the target's shaders into the library `ShaderLibrary.default` and
    /// `makeDefaultLibrary()` load.
    fn shaders(&self, unit: &Unit, state: &mut State) -> Result<()> {
        let mut sources = Vec::new();
        for input in plan::shaders(unit) {
            let Some(path) = input.path() else { continue };
            let flags = unit.settings.expand(&input.flags);
            let flags: Vec<String> = flags.split_whitespace().map(str::to_owned).collect();
            shaders::check_flags(&input.name, &flags)?;
            sources.push(shaders::Source {
                path: path.to_owned(),
                flags,
            });
        }
        if sources.is_empty() {
            return Ok(());
        }
        if !unit.kind.is_bundle() {
            println!(
                "warning: {}: a static library has no resources: its Metal shaders are left out, add them to the app.",
                unit.target.name
            );
            return Ok(());
        }
        let metal = self
            .metal
            .context("the Metal compiler was not looked for")?;
        let mut compiler_flags = flags::metal(&unit.settings)?;
        let products = unix(&self.layout.products);
        compiler_flags.extend([format!("-I{products}/include"), format!("-F{products}")]);
        let library = shaders::compile(
            metal,
            &shaders::Job {
                name: &unit.target.name,
                sources: &sources,
                deployment_target: &unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET"),
                sdk: &self.sdk.sdk_dir,
                compiler_flags,
                linker_flags: flags::metal_link(&unit.settings)?,
                directory: &self.temporary(unit).join("Metal"),
                zone: &self.layout.intermediates,
                root: Path::new(&unit.settings.string("SRCROOT")),
            },
        )?;
        let name = format!("{}.metallib", unit.settings.string(plan::METAL_LIBRARY));
        let to = state.wrapper.join(name);
        self.guard(&to)?;
        state.copy(&library, &to, unit)
    }

    // MARK: Headers and modules

    /// Where a framework's own Swift code sees its Objective-C headers from.
    fn underlying(&self, unit: &Unit) -> PathBuf {
        self.temporary(unit).join("Underlying")
    }

    fn has_module_map(&self, unit: &Unit, wrapper: &Path) -> bool {
        let settings = &unit.settings;
        !settings.string("MODULEMAP_FILE").is_empty()
            || (settings.bool("DEFINES_MODULE")
                && wrapper.join("Headers").join(umbrella(unit)).is_file())
    }

    fn headers(&self, unit: &Unit, phases: &[&Phase], state: &State) -> Result<()> {
        let public = match unit.kind {
            Kind::Framework => state.wrapper.join("Headers"),
            Kind::StaticLibrary => self.layout.products.join("usr/local/include"),
            _ => return Ok(()),
        };
        for input in phases
            .iter()
            .filter(|p| p.kind == PhaseKind::Headers)
            .flat_map(|p| &p.inputs)
        {
            let has = |name: &str| input.attributes.iter().any(|a| a == name);
            let directory = if has("Public") {
                public.clone()
            } else if has("Private") {
                public.with_file_name("PrivateHeaders")
            } else {
                continue;
            };
            if let Some(path) = input.path() {
                self.guard(&directory.join(&input.name))?;
                std::fs::create_dir_all(&directory)?;
                place(path, &directory.join(&input.name))?;
            }
        }
        if unit.kind != Kind::Framework || !self.has_module_map(unit, &state.wrapper) {
            return Ok(());
        }
        let map = self.module_map(unit)?;
        let framework = self.underlying(unit).join(&unit.product);
        self.guard(&framework)?;
        std::fs::create_dir_all(framework.join("Modules"))?;
        write_if_changed(&framework.join("Modules/module.modulemap"), map.as_bytes())?;
        for folder in ["Headers", "PrivateHeaders"] {
            let source = state.wrapper.join(folder);
            if !source.is_dir() {
                continue;
            }
            std::fs::create_dir_all(framework.join(folder))?;
            for entry in std::fs::read_dir(source)? {
                let entry = entry?;
                place(
                    &entry.path(),
                    &framework.join(folder).join(entry.file_name()),
                )?;
            }
        }
        std::fs::create_dir_all(state.wrapper.join("Modules"))?;
        std::fs::write(state.wrapper.join("Modules/module.modulemap"), map)?;
        Ok(())
    }

    fn module_map(&self, unit: &Unit) -> Result<String> {
        let file = unit.settings.string("MODULEMAP_FILE");
        if !file.is_empty() {
            let path = flags::from_root(&unit.settings, &file);
            return std::fs::read_to_string(&path)
                .with_context(|| format!("Could not read {path} (MODULEMAP_FILE)"));
        }
        Ok(format!(
            "framework module {} {{\n  umbrella header \"{}\"\n  export *\n\n  module * {{ export * }}\n}}\n",
            self.module(unit),
            umbrella(unit)
        ))
    }

    fn interface_header(&self, unit: &Unit) -> String {
        match unit.settings.string("SWIFT_OBJC_INTERFACE_HEADER_NAME") {
            name if name.is_empty() => format!("{}-Swift.h", self.module(unit)),
            name => name,
        }
    }

    /// Flags that let sources of `unit` find headers and frameworks beside its settings' own.
    fn search_flags(&self, unit: &Unit) -> Result<Vec<String>> {
        let products = self.layout.products.to_string_lossy().into_owned();
        let mut out = vec![
            format!("-I{}", self.derived(unit).display()),
            format!("-I{products}/include"),
            format!("-I{products}/usr/local/include"),
            format!("-F{products}"),
        ];
        for directory in self.plan.projects[unit.project].header_directories()? {
            out.push(format!("-iquote{}", directory.display()));
        }
        for input in frameworks(unit) {
            let Some(path) = input.path() else { continue };
            let library = binary_library(path, self.arch)?;
            match &library.path {
                p if p.extension().is_some_and(|e| e == "framework") => {
                    out.push(format!("-F{}", parent(p)));
                }
                p => {
                    let headers = library.headers.as_deref();
                    out.push(format!(
                        "-I{}",
                        headers.unwrap_or(Path::new(&parent(p))).display()
                    ));
                }
            }
        }
        Ok(out)
    }

    // MARK: Sources

    fn sources(&self, unit: &Unit, phase: &Phase, symbols: Option<&Path>) -> Result<Vec<PathBuf>> {
        let inputs: Vec<(&Input, &Path)> = phase
            .inputs
            .iter()
            .filter(|i| is_compiled(&i.file_type))
            .filter_map(|i| Some((i, i.path()?)))
            .collect();
        let (swift, clang): (Vec<_>, Vec<_>) = inputs
            .into_iter()
            .partition(|(i, _)| i.file_type == "sourcecode.swift");
        let search = self.search_flags(unit)?;
        let mut objects = Vec::new();
        // Swift first: Objective-C imports the header it generates.
        if !swift.is_empty() {
            let files: Vec<&Path> = swift.iter().map(|(_, p)| *p).chain(symbols).collect();
            objects.extend(self.compile_swift(unit, &files, &search)?);
        }
        if !clang.is_empty() {
            objects.extend(self.compile_clang(unit, &clang, &search)?);
        }
        Ok(objects)
    }

    fn compile_swift(
        &self,
        unit: &Unit,
        files: &[&Path],
        search: &[String],
    ) -> Result<Vec<PathBuf>> {
        let module = self.module(unit);
        let temporary = self.temporary(unit);
        println!(
            "Compiling {} ({} Swift files)",
            unit.target.name,
            files.len()
        );
        let mut seen = BTreeSet::new();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            if !seen.insert(name.to_lowercase()) {
                bail!(
                    "Target {} has two Swift files named {name}: Swift wants different names in a module.",
                    unit.target.name
                );
            }
        }
        let settings = flags::swift(&unit.settings);
        let whole = settings.iter().any(|f| f == "-whole-module-optimization");
        let mut map = serde_json::Map::new();
        let own = |name: &str| unix(&temporary.join(name));
        map.insert(
            String::new(),
            json!({ "swift-dependencies": own("module.swiftdeps"), "diagnostics": own("module.dia") }),
        );
        let mut objects = Vec::new();
        for file in files {
            let stem = file.file_stem().unwrap_or_default().to_string_lossy();
            let object = temporary.join(format!("{stem}.swift.o"));
            let mut entry = json!({ "object": unix(&object) });
            if !whole {
                entry["swift-dependencies"] = own(&format!("{stem}.swiftdeps")).into();
            }
            map.insert(unix(file), entry);
            objects.push(object);
        }
        let map_path = temporary.join("output-file-map.json");
        write_if_changed(&map_path, &serde_json::to_vec_pretty(&map)?)?;

        let built_module = temporary.join(format!("{module}.swiftmodule"));
        let header = self.derived(unit).join(self.interface_header(unit));
        let mut arguments: Vec<String> = vec![
            "-module-name".into(),
            module.clone(),
            "-target".into(),
            self.target_triple(unit),
            "-sdk".into(),
            unix(&self.sdk.sdk_dir),
            "-resource-dir".into(),
            unix(&self.sdk.swift_resources()),
            "-module-cache-path".into(),
            unix(self.module_cache),
            "-output-file-map".into(),
            unix(&map_path),
            "-emit-module".into(),
            "-emit-module-path".into(),
            unix(&built_module),
            "-emit-objc-header".into(),
            "-emit-objc-header-path".into(),
            unix(&header),
            "-c".into(),
            format!("-j{}", jobs()),
        ];
        if whole {
            // One object per file, as the output file map says, instead of one for all.
            arguments.extend(["-num-threads".into(), jobs().to_string()]);
        }
        arguments.extend(self.sdk.swift_flags());
        if is_library_source(unit.kind, files)? {
            arguments.push("-parse-as-library".into());
        }
        let products = unix(&self.layout.products);
        arguments.extend(["-I".into(), products.clone()]);
        if unit.kind == Kind::Framework && self.underlying(unit).join(&unit.product).is_dir() {
            // Before the products, whose module map names the header being generated.
            arguments.extend([
                "-F".into(),
                unix(&self.underlying(unit)),
                "-import-underlying-module".into(),
            ]);
        }
        arguments.extend(["-F".into(), products]);
        arguments.extend(self.packages.swift_flags.iter().cloned());
        arguments.extend(settings);
        for flag in search {
            if let Some(path) = flag.strip_prefix("-F") {
                arguments.extend(["-F".into(), path.into()]);
            }
            arguments.extend(["-Xcc".into(), flag.clone()]);
        }
        arguments.extend(files.iter().map(|f| unix(f)));

        // The command line of a big target is longer than Windows takes.
        let response = temporary.join("swiftc.resp");
        let text: String = arguments.iter().map(|a| quoted(a) + "\n").collect();
        std::fs::write(&response, text)?;
        let mut command = self.swift.tool("swiftc");
        command.arg(format!("@{}", unix(&response)));
        // Relative paths in messages and in #fileID start at the project.
        command.current_dir(unit.settings.string("SRCROOT"));
        self.run(command, &format!("Could not compile {}", unit.target.name))?;

        // Where the targets that import it look.
        let triple = format!("{}-apple-ios", self.arch);
        let modules = match unit.kind {
            Kind::Framework => self.layout.products.join(&unit.product).join("Modules"),
            Kind::StaticLibrary => self.layout.products.clone(),
            _ => return Ok(objects),
        };
        let directory = modules.join(format!("{module}.swiftmodule"));
        self.guard(&directory)?;
        std::fs::create_dir_all(&directory)?;
        place(
            &built_module,
            &directory.join(format!("{triple}.swiftmodule")),
        )?;
        let documentation = built_module.with_extension("swiftdoc");
        if documentation.is_file() {
            place(
                &documentation,
                &directory.join(format!("{triple}.swiftdoc")),
            )?;
        }
        let name = self.interface_header(unit);
        if unit.kind == Kind::Framework {
            let wrapper = self.layout.products.join(&unit.product);
            std::fs::create_dir_all(wrapper.join("Headers"))?;
            place(&header, &wrapper.join("Headers").join(&name))?;
            let map = if self.has_module_map(unit, &wrapper) {
                format!(
                    "{}\nmodule {module}.Swift {{\n  header \"{name}\"\n  requires objc\n}}\n",
                    self.module_map(unit)?
                )
            } else {
                format!("framework module {module} {{\n  header \"{name}\"\n  requires objc\n}}\n")
            };
            std::fs::write(modules.join("module.modulemap"), map)?;
        } else {
            let include = self.layout.products.join("include");
            std::fs::create_dir_all(&include)?;
            place(&header, &include.join(&name))?;
        }
        Ok(objects)
    }

    fn compile_clang(
        &self,
        unit: &Unit,
        files: &[(&Input, &Path)],
        search: &[String],
    ) -> Result<Vec<PathBuf>> {
        let temporary = self.temporary(unit);
        let mut names = BTreeSet::new();
        let mut work = Vec::new();
        for (input, path) in files {
            let language = Language::of(&input.file_type).context("not a C source")?;
            let mut name = input.name.clone();
            while !names.insert(name.to_lowercase()) {
                name = format!("_{name}");
            }
            let object = temporary.join(format!("{name}.o"));
            let mut arguments: Vec<String> = vec![
                "-target".into(),
                self.target_triple(unit),
                "-isysroot".into(),
                unix(&self.sdk.sdk_dir),
                "-fmodule-name=".to_owned() + &self.module(unit),
            ];
            arguments.extend(flags::clang(&unit.settings, language));
            if arguments.iter().any(|a| a == "-fmodules") {
                arguments.push(format!("-fmodules-cache-path={}", unix(self.module_cache)));
            }
            arguments.extend(search.iter().cloned());
            arguments.extend(self.packages.clang_flags.iter().cloned());
            arguments.extend(
                unit.settings
                    .expand(&input.flags)
                    .split_whitespace()
                    .map(str::to_owned),
            );
            arguments.extend([
                "-MD".into(),
                "-MF".into(),
                unix(&object.with_extension("d")),
                "-c".into(),
                unix(path),
                "-o".into(),
                unix(&object),
            ]);
            work.push((object, arguments));
        }
        let stale: Vec<&(PathBuf, Vec<String>)> = work
            .iter()
            .filter(|(object, arguments)| !is_current(object, arguments))
            .collect();
        if !stale.is_empty() {
            println!("Compiling {} ({} C files)", unit.target.name, stale.len());
        }
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let error = Mutex::new(None);
        std::thread::scope(|scope| {
            for _ in 0..jobs().min(stale.len()) {
                scope.spawn(|| {
                    while !failed.load(Ordering::Relaxed) {
                        let Some((object, arguments)) =
                            stale.get(next.fetch_add(1, Ordering::Relaxed))
                        else {
                            break;
                        };
                        if let Err(e) = self.compile_one(unit, object, arguments) {
                            failed.store(true, Ordering::Relaxed);
                            error.lock().unwrap().get_or_insert(e);
                        }
                    }
                });
            }
        });
        if let Some(error) = error.into_inner().unwrap() {
            return Err(error);
        }
        Ok(work.into_iter().map(|(object, _)| object).collect())
    }

    fn compile_one(&self, unit: &Unit, object: &Path, arguments: &[String]) -> Result<()> {
        let record = object.with_extension("resp");
        let text: String = arguments.iter().map(|a| quoted(a) + "\n").collect();
        std::fs::write(&record, text)?;
        let mut command = self.swift.tool("clang");
        command.arg(format!("@{}", unix(&record)));
        command.current_dir(unit.settings.string("SRCROOT"));
        let result = self.run(command, &format!("Could not compile {}", unit.target.name));
        if result.is_err() {
            // Not to be taken for an up-to-date object next time.
            let _ = std::fs::remove_file(object);
        }
        result
    }

    // MARK: Link

    fn binary(
        &self,
        index: usize,
        phases: &[&Phase],
        objects: &[PathBuf],
        state: &State,
    ) -> Result<()> {
        let unit = &self.plan.units[index];
        if objects.is_empty() || matches!(unit.kind, Kind::Bundle | Kind::Aggregate) {
            return Ok(());
        }
        if unit.kind == Kind::StaticLibrary {
            let output = self.layout.products.join(&unit.product);
            self.guard(&output)?;
            if output.exists() {
                std::fs::remove_file(&output)?;
            }
            let response = self.temporary(unit).join("ar.resp");
            let list: String = objects.iter().map(|o| quoted(&unix(o)) + "\n").collect();
            std::fs::write(&response, list)?;
            let mut command = self.swift.tool("llvm-ar");
            command
                .args(["--format=darwin", "rcsD"])
                .arg(&output)
                .arg(format!("@{}", unix(&response)));
            return self.run(command, &format!("Could not archive {}", unit.target.name));
        }

        println!("Linking {}", unit.target.name);
        let resources = self.sdk.swift_resources();
        let exe = std::env::consts::EXE_SUFFIX;
        let output = state.wrapper.join(self.executable(unit));
        self.guard(&output)?;
        let mut arguments: Vec<String> = vec![
            "-target".into(),
            self.target_triple(unit),
            "-isysroot".into(),
            unix(&self.sdk.sdk_dir),
            "-resource-dir".into(),
            unix(&resources.join("clang")),
            "-fuse-ld=lld".into(),
            format!(
                "--ld-path={}",
                unix(&self.sdk.toolset_bin().join(format!("ld64.lld{exe}")))
            ),
            format!("-L{}", unix(&resources.join("iphoneos"))),
            format!("-L{}", unix(&self.sdk.sdk_dir.join("usr/lib/swift"))),
            "-Xlinker".into(),
            "-rpath".into(),
            "-Xlinker".into(),
            "/usr/lib/swift".into(),
            "-fobjc-link-runtime".into(),
            // Signed at the end, with the bundle.
            "-Xlinker".into(),
            "-no_adhoc_codesign".into(),
            format!("-L{}", unix(&self.layout.products)),
            format!("-F{}", unix(&self.layout.products)),
        ];
        match unit.kind {
            Kind::Framework => {
                let version = |name: &str| {
                    let value = unit.settings.string(name);
                    if value.is_empty() {
                        "1".to_owned()
                    } else {
                        value
                    }
                };
                arguments.extend([
                    "-dynamiclib".into(),
                    "-install_name".into(),
                    unit.settings.string("LD_DYLIB_INSTALL_NAME"),
                    "-compatibility_version".into(),
                    version("DYLIB_COMPATIBILITY_VERSION"),
                    "-current_version".into(),
                    version("DYLIB_CURRENT_VERSION"),
                ]);
            }
            Kind::Extension => {
                arguments
                    .extend(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"].map(Into::into));
            }
            // Symbols in the app's crash reports.
            _ => arguments.push("-rdynamic".into()),
        }
        arguments.extend(objects.iter().map(|o| unix(o)));
        for input in phases
            .iter()
            .filter(|p| p.kind == PhaseKind::Frameworks)
            .flat_map(|p| &p.inputs)
        {
            arguments.extend(self.link_input(unit, input)?);
        }
        if let Some(library) = &self.packages.libraries[index] {
            arguments.push(unix(library));
        }
        arguments.extend(flags::link(&unit.settings));
        let is_cpp = |unit: &Unit| {
            unit.target
                .phases
                .iter()
                .filter(|p| p.kind == PhaseKind::Sources)
                .flat_map(|p| &p.inputs)
                .any(|i| Language::of(&i.file_type).is_some_and(Language::is_cpp))
        };
        let linked = |i: &usize| *i == index || self.plan.units[*i].kind == Kind::StaticLibrary;
        let mut units = std::iter::once(index).chain(unit.dependencies.iter().copied());
        if units.any(|i| linked(&i) && is_cpp(&self.plan.units[i])) {
            arguments.push("-lc++".into());
        }
        arguments.extend(["-o".into(), unix(&output)]);

        let response = self.temporary(unit).join("link.resp");
        let text: String = arguments.iter().map(|a| quoted(a) + "\n").collect();
        std::fs::write(&response, text)?;
        let mut command = self.swift.tool("clang");
        command.arg(format!("@{}", unix(&response)));
        command.current_dir(unit.settings.string("SRCROOT"));
        self.run(command, &format!("Could not link {}", unit.target.name))?;
        set_executable(&output)?;
        if matches!(unit.kind, Kind::App | Kind::Extension) {
            self.packages.copy_resources(
                &output,
                &state.wrapper,
                &unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET"),
            )?;
        }
        Ok(())
    }

    fn link_input(&self, unit: &Unit, input: &Input) -> Result<Vec<String>> {
        let weak = input.attributes.iter().any(|a| a == "Weak");
        let framework = |name: &str| {
            let flag = if weak {
                "-weak_framework"
            } else {
                "-framework"
            };
            vec![flag.to_owned(), name.to_owned()]
        };
        let stem = |path: &Path| {
            let stem = path.file_stem().unwrap_or_default();
            stem.to_string_lossy().into_owned()
        };
        Ok(match &input.location {
            // Linked through the generated package's library.
            Location::Package(_) => Vec::new(),
            Location::Sdk(path) => {
                let path = Path::new(path);
                if path.extension().is_some_and(|e| e == "framework") {
                    framework(&stem(path))
                } else {
                    let name = stem(path);
                    let flag = if weak { "-weak-l" } else { "-l" };
                    vec![format!(
                        "{flag}{}",
                        name.strip_prefix("lib").unwrap_or(&name)
                    )]
                }
            }
            Location::Product(id) => {
                let other = self.dependency(unit, id)?;
                match other.kind {
                    Kind::Framework => framework(&stem(Path::new(&other.product))),
                    Kind::StaticLibrary => {
                        vec![unix(&self.layout.products.join(&other.product))]
                    }
                    _ => bail!(
                        "Target {} links {}, which is not a library.",
                        unit.target.name,
                        other.product
                    ),
                }
            }
            Location::File(path) => {
                let library = binary_library(path, self.arch)?.path;
                if library.extension().is_some_and(|e| e == "framework") {
                    let mut out = vec![format!("-F{}", parent(&library))];
                    out.extend(framework(&stem(&library)));
                    out
                } else {
                    vec![unix(&library)]
                }
            }
            Location::ProductNamed(name) | Location::Remote(_, name) => {
                bail!("{name} is built by no target")
            }
        })
    }

    /// The unit of `unit`'s dependency with the target ID `id`.
    fn dependency(&self, unit: &Unit, id: &str) -> Result<&Unit> {
        unit.dependencies
            .iter()
            .map(|d| &self.plan.units[*d])
            .find(|u| u.target.id == id)
            .with_context(|| format!("target {id} is not a dependency of {}", unit.target.name))
    }

    // MARK: Resources and copies

    fn resources(&self, unit: &Unit, phase: &Phase, state: &mut State) -> Result<()> {
        let file = unit.settings.string("INFOPLIST_FILE");
        let info = normalize(Path::new(&flags::from_root(&unit.settings, &file)));
        for input in &phase.inputs {
            let source = match &input.location {
                Location::File(path) => path.clone(),
                Location::Product(id) => self
                    .layout
                    .products
                    .join(&self.dependency(unit, id)?.product),
                _ => bail!("{} is not a resource", input.name),
            };
            if !file.is_empty() && source == info {
                println!(
                    "warning: {}: {} is the target's Info.plist and is not copied as a resource too.",
                    unit.target.name, input.name
                );
                continue;
            }
            // Compiled before the phases.
            if input.file_type == "folder.assetcatalog" {
                continue;
            }
            let mut to = state.wrapper.clone();
            if let Some(region) = &input.region {
                to.push(format!("{region}.lproj"));
            }
            let to = to.join(&input.name);
            self.guard(&to)?;
            state.copy(&source, &to, unit)?;
        }
        Ok(())
    }

    fn copy(
        &self,
        unit: &Unit,
        phase: &Phase,
        folder: &str,
        path: &str,
        state: &mut State,
    ) -> Result<()> {
        let path = unit.settings.expand(path);
        let base = match folder {
            "1" | "6" | "7" => state.wrapper.clone(),
            "10" => state.wrapper.join("Frameworks"),
            "11" => state.wrapper.join("SharedFrameworks"),
            "12" => state.wrapper.join("SharedSupport"),
            "13" => state.wrapper.join("PlugIns"),
            "16" => self.layout.products.clone(),
            _ => bail!(
                "Target {}: the phase '{}' copies files outside of the app, which compote does not do.",
                unit.target.name,
                phase.name
            ),
        };
        let directory = normalize(&base.join(path.trim_start_matches('/')));
        if !directory.starts_with(normalize(&self.layout.products)) {
            bail!(
                "Target {}: the phase '{}' copies files outside of the build directory.",
                unit.target.name,
                phase.name
            );
        }
        for input in &phase.inputs {
            let source = match &input.location {
                Location::File(path) => binary_library(path, self.arch)?.path,
                Location::Product(id) => self
                    .layout
                    .products
                    .join(&self.dependency(unit, id)?.product),
                // Static, and in the binary already.
                Location::Package(_) => continue,
                _ => bail!("{} can't be copied", input.name),
            };
            let name = source.file_name().context("a file has no name")?.to_owned();
            if source.extension().is_some_and(|e| e == "framework") && is_static(&source)? {
                continue;
            }
            let mut to = directory.clone();
            if let Some(region) = &input.region {
                to.push(format!("{region}.lproj"));
            }
            let to = to.join(name);
            self.guard(&to)?;
            state.copy(&source, &to, unit)?;
            if input.attributes.iter().any(|a| a == "RemoveHeadersOnCopy")
                || source.extension().is_some_and(|e| e == "framework")
            {
                for folder in ["Headers", "PrivateHeaders", "Modules"] {
                    if to.join(folder).is_dir() {
                        std::fs::remove_dir_all(to.join(folder))?;
                    }
                }
            }
            // A framework finds the resources of its packages in the app.
            if let Some(stem) = to.file_stem()
                && to.extension().is_some_and(|e| e == "framework")
                && unit.kind == Kind::App
            {
                self.packages.copy_resources(
                    &to.join(stem),
                    &state.wrapper,
                    &unit.settings.string("IPHONEOS_DEPLOYMENT_TARGET"),
                )?;
            }
        }
        Ok(())
    }

    // MARK: Scripts

    fn script(&self, unit: &Unit, phase: &Phase) -> Result<()> {
        let PhaseKind::Script {
            shell,
            script,
            inputs,
            outputs,
        } = &phase.kind
        else {
            return Ok(());
        };
        if self.scripts != Some(Scripts::Run) {
            println!(
                "warning: {}: skipped the script phase '{}'.",
                unit.target.name, phase.name
            );
            return Ok(());
        }
        println!("Running script '{}' of {}", phase.name, unit.target.name);
        let file = self
            .temporary(unit)
            .join(format!("Script-{}.sh", guard::directory_name(&phase.id)));
        self.guard(&file)?;
        std::fs::write(&file, script)?;
        let shell = if shell.is_empty() { "/bin/sh" } else { shell };
        let program = find_shell(shell).with_context(|| {
            format!(
                "The script phase '{}' of {} needs {shell}, which is not on this computer{}. Install it, or pass --scripts skip.",
                phase.name,
                unit.target.name,
                if cfg!(windows) { " (Git for Windows has sh)" } else { "" }
            )
        })?;
        let mut command = Command::new(program);
        command.arg(unix(&file));
        command.current_dir(unit.settings.string("SRCROOT"));
        for (name, value) in unit.settings.all() {
            command.env(name, value);
        }
        for (kind, paths) in [("INPUT", inputs), ("OUTPUT", outputs)] {
            command.env(format!("SCRIPT_{kind}_FILE_COUNT"), paths.len().to_string());
            for (at, path) in paths.iter().enumerate() {
                command.env(
                    format!("SCRIPT_{kind}_FILE_{at}"),
                    flags::from_root(&unit.settings, &unit.settings.expand(path)),
                );
            }
        }
        self.run(
            command,
            &format!(
                "The script phase '{}' of {} failed",
                phase.name, unit.target.name
            ),
        )
    }

    /// Runs a tool, passing on what it prints.
    fn run(&self, mut command: Command, failure: &str) -> Result<()> {
        if self.verbose {
            println!("{command:?}");
        }
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Could not run {program}"))?;
        if let Some(stream) = child.stderr.take() {
            let mut stream = BufReader::new(stream);
            let mut line = Vec::new();
            while stream.read_until(b'\n', &mut line)? > 0 {
                let text = String::from_utf8_lossy(&line);
                if self.verbose || !text.contains(LLD_PLATFORM_WARNING) {
                    eprint!("{text}");
                }
                line.clear();
            }
        }
        if !child.wait()?.success() {
            bail!("{failure}");
        }
        Ok(())
    }
}

struct State {
    /// The bundle being made.
    wrapper: PathBuf,
    /// Files copied so far, to tell two with one destination.
    written: BTreeSet<PathBuf>,
}

impl State {
    fn copy(&mut self, source: &Path, to: &Path, unit: &Unit) -> Result<()> {
        if !self.written.insert(to.to_owned()) {
            bail!(
                "Target {} has two files that go to {} in the app: rename or remove one.",
                unit.target.name,
                to.strip_prefix(&self.wrapper).unwrap_or(to).display()
            );
        }
        std::fs::create_dir_all(to.parent().context("no destination")?)?;
        copy_recursively(source, to).with_context(|| format!("Could not copy {}", source.display()))
    }
}

fn frameworks(unit: &Unit) -> impl Iterator<Item = &Input> {
    unit.target
        .phases
        .iter()
        .filter(|p| p.kind == PhaseKind::Frameworks)
        .flat_map(|p| &p.inputs)
}

fn umbrella(unit: &Unit) -> String {
    format!("{}.h", unit.settings.string("PRODUCT_NAME"))
}

pub(crate) fn jobs() -> usize {
    std::thread::available_parallelism().map_or(2, usize::from)
}

fn parent(path: &Path) -> String {
    unix(path.parent().unwrap_or(Path::new(".")))
}

/// A path with `/`, which the tools take on Windows too, and need in response files.
pub(crate) fn unix(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// An argument in a response file.
pub(crate) fn quoted(argument: &str) -> String {
    format!(
        "\"{}\"",
        argument.replace('\\', "\\\\").replace('"', "\\\"")
    )
}

/// Copies a file with its date, so that what depends on it is built again only when it changed.
fn place(source: &Path, to: &Path) -> Result<()> {
    let data = std::fs::metadata(source)
        .with_context(|| format!("Could not read {}", source.display()))?;
    if std::fs::metadata(to)
        .is_ok_and(|t| t.len() == data.len() && t.modified().ok() == data.modified().ok())
    {
        return Ok(());
    }
    std::fs::copy(source, to).with_context(|| format!("Could not copy {}", source.display()))?;
    std::fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(data.modified()?)?;
    Ok(())
}

/// Whether an object was made by the same command from files that have not changed since.
pub(crate) fn is_current(object: &Path, arguments: &[String]) -> bool {
    let modified =
        |path: &Path| -> Option<SystemTime> { std::fs::metadata(path).ok()?.modified().ok() };
    let Some(built) = modified(object) else {
        return false;
    };
    let text: String = arguments.iter().map(|a| quoted(a) + "\n").collect();
    if std::fs::read_to_string(object.with_extension("resp")).ok() != Some(text) {
        return false;
    }
    std::fs::read_to_string(object.with_extension("d")).is_ok_and(|rules| {
        dependencies(&rules)
            .iter()
            .all(|path| modified(Path::new(path)).is_some_and(|t| t <= built))
    })
}

/// The files a make rule written by clang lists.
fn dependencies(rules: &str) -> Vec<String> {
    let rules = rules.replace("\\\r\n", " ").replace("\\\n", " ");
    // The target ends at the first colon followed by a space: a drive's is not.
    let Some((_, files)) = rules.split_once(": ") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut item = String::new();
    let mut chars = files.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some(' ' | '#')) => {
                item.extend(chars.next());
            }
            '$' if chars.peek() == Some(&'$') => item.extend(chars.next()),
            c if c.is_whitespace() => {
                if !item.is_empty() {
                    out.push(std::mem::take(&mut item));
                }
            }
            c => item.push(c),
        }
    }
    if !item.is_empty() {
        out.push(item);
    }
    out
}

/// Whether swiftc must not take the first statements of the only file for a program.
fn is_library_source(kind: Kind, files: &[&Path]) -> Result<bool> {
    let [file] = files else {
        // With several files, only main.swift is one.
        return Ok(false);
    };
    if kind != Kind::App {
        return Ok(true);
    }
    let source = std::fs::read_to_string(file)
        .with_context(|| format!("Could not read {}", file.display()))?;
    Ok(source.lines().any(|line| {
        let line = line.trim_start();
        ["@main", "@UIApplicationMain"]
            .iter()
            .any(|a| line.starts_with(a))
    }))
}

struct Library {
    path: PathBuf,
    headers: Option<PathBuf>,
}

/// The library itself: for an XCFramework, its part for iOS devices.
fn binary_library(path: &Path, arch: &str) -> Result<Library> {
    if path.extension().is_none_or(|e| e != "xcframework") {
        return Ok(Library {
            path: path.to_owned(),
            headers: None,
        });
    }
    let info = plist::Value::from_file(path.join("Info.plist"))
        .with_context(|| format!("Could not read {}/Info.plist", path.display()))?;
    let libraries = info
        .as_dictionary()
        .and_then(|d| d.get("AvailableLibraries"))
        .and_then(plist::Value::as_array)
        .context("an XCFramework lists no library")?;
    for library in libraries.iter().filter_map(plist::Value::as_dictionary) {
        let get = |key: &str| library.get(key).and_then(plist::Value::as_string);
        let has_arch = library
            .get("SupportedArchitectures")
            .and_then(plist::Value::as_array)
            .is_some_and(|a| a.iter().any(|a| a.as_string() == Some(arch)));
        if get("SupportedPlatform") != Some("ios")
            || get("SupportedPlatformVariant").is_some()
            || !has_arch
        {
            continue;
        }
        let directory = path.join(get("LibraryIdentifier").unwrap_or_default());
        return Ok(Library {
            path: directory.join(get("LibraryPath").unwrap_or_default()),
            headers: get("HeadersPath").map(|h| directory.join(h)),
        });
    }
    bail!(
        "{} has no library for iOS devices ({arch}).",
        path.display()
    )
}

/// Whether a framework's binary is an archive, already in what links it.
fn is_static(framework: &Path) -> Result<bool> {
    use std::io::Read;
    let binary = framework.join(framework.file_stem().unwrap_or_default());
    let mut start = [0u8; 8];
    let mut file = std::fs::File::open(&binary)
        .with_context(|| format!("Could not read {}", binary.display()))?;
    Ok(file.read(&mut start)? == 8 && &start == b"!<arch>\n")
}

/// The shell of a script phase. On Windows, the one of that name on the PATH, but not
/// System32's `bash`, which starts WSL.
fn find_shell(shell: &str) -> Option<PathBuf> {
    if cfg!(not(windows)) {
        let path = PathBuf::from(shell.split_whitespace().next()?);
        return path.is_file().then_some(path);
    }
    let name = shell.split_whitespace().next()?.rsplit('/').next()?;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|d| !d.to_string_lossy().to_lowercase().contains("system32"))
        .map(|d| d.join(format!("{name}.exe")))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_dependencies_clang_writes() {
        assert_eq!(
            dependencies("C:/out/a.o: C:/My\\ App/a.m \\\n  C:\\sdk\\b.h \\\r\n  /c$$d.h\n"),
            ["C:/My App/a.m", "C:\\sdk\\b.h", "/c$d.h"]
        );
    }

    #[test]
    fn a_single_file_with_main_is_not_a_script() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("App.swift");
        std::fs::write(&file, "import SwiftUI\n\n@main\nstruct A: App {}\n").unwrap();
        assert!(is_library_source(Kind::App, &[&file]).unwrap());
        std::fs::write(&file, "print(\"@main\")\n").unwrap();
        assert!(!is_library_source(Kind::App, &[&file]).unwrap());
        assert!(is_library_source(Kind::Framework, &[&file]).unwrap());
    }

    #[test]
    fn picks_the_device_part_of_an_xcframework() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Kit.xcframework");
        std::fs::create_dir_all(&root).unwrap();
        let entry = |id: &str, variant: Option<&str>| {
            let variant = variant.map_or(String::new(), |v| {
                format!("<key>SupportedPlatformVariant</key><string>{v}</string>")
            });
            format!(
                "<dict><key>LibraryIdentifier</key><string>{id}</string><key>LibraryPath</key><string>Kit.framework</string><key>SupportedPlatform</key><string>ios</string>{variant}<key>SupportedArchitectures</key><array><string>arm64</string></array></dict>"
            )
        };
        std::fs::write(
            root.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>AvailableLibraries</key><array>{}{}</array></dict></plist>",
                entry("ios-arm64-simulator", Some("simulator")),
                entry("ios-arm64", None)
            ),
        )
        .unwrap();
        assert_eq!(
            binary_library(&root, "arm64").unwrap().path,
            root.join("ios-arm64").join("Kit.framework")
        );
        assert!(binary_library(&root, "armv7").is_err());
    }
}
