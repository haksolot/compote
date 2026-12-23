//! `compote sdk`: installs the Darwin SDK in `<config>/darwin.xtoolsdk`, from Xcode.xip,
//! extracted natively, from an Xcode.app or from a `darwin.xtoolsdk` made elsewhere, in the two
//! layouts of the Swift implementation's `SDKBuilder`: full, or slim.

pub mod cpio;
pub mod extract;
pub mod filter;
pub mod links;
pub mod llvm;
pub mod macros;
pub mod pbzx;
pub mod source;
pub mod space;
pub mod swap;
pub mod toolset;
pub mod xar;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};

use crate::build::sdk::{DarwinSdk, installed_bundle};
use filter::Flavor;
use source::Source;
use swap::Replacement;
use toolset::Toolset;

/// Version stamp of SDKs built here; the Swift implementation writes
/// `epoch=6,darwinTools=1.1.0,oam=1.4.1` for the bundles it builds.
pub const SDK_VERSION: &str = "epoch=6,builder=rust";
pub const BUNDLE: &str = "darwin.xtoolsdk";
const VERSION_FILE: &str = "darwin-sdk-version.txt";
const SLIM_MARKER: &str = "slim-marker";

pub fn bundle_path() -> Result<PathBuf> {
    installed_bundle()
}

pub struct InstallOptions {
    /// Xcode.xip, Xcode.app or a `darwin.xtoolsdk`.
    pub path: PathBuf,
    /// Keep only what this version of compote builds with; see [`Flavor`].
    pub slim: bool,
    pub dry_run: bool,
    /// A directory with `bin/ld64.lld` (and optionally `bin/OpenAppleMacrosServer` and
    /// `plugins/`) to use as the toolset instead of compote's.
    pub toolset: Option<PathBuf>,
    /// List every path left out, not only the first ones.
    pub verbose: bool,
}

/// The processor of the computer an SDK is built for: its tools run there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Arch {
    /// This computer's
    Auto,
    #[value(name = "x86_64")]
    X86_64,
    #[value(name = "arm64", alias = "aarch64")]
    Arm64,
}

impl Arch {
    fn name(self) -> &'static str {
        match self {
            Self::Auto => std::env::consts::ARCH,
            Self::X86_64 => "x86_64",
            Self::Arm64 => "aarch64",
        }
    }
}

pub fn install(options: &InstallOptions) -> Result<()> {
    let start = Instant::now();
    let bundle = bundle_path()?;
    let source = Source::open(&options.path)?;
    if !options.slim && source.is_slim() {
        bail!(
            "{} is a slim SDK: --full needs Xcode.xip, Xcode.app or a full SDK",
            options.path.display()
        );
    }
    if !write_bundle(&source, &bundle, options, Arch::Auto)? {
        return Ok(());
    }
    println!(
        "Installed the Darwin SDK at {} in {:.0} s",
        bundle.display(),
        start.elapsed().as_secs_f64()
    );
    status()
}

/// `compote sdk build`: a slim `<output>/darwin.xtoolsdk`, as the Swift implementation's, for
/// `compote sdk install` on another computer.
pub fn build(path: &Path, output: &Path, arch: Arch, toolset: Option<PathBuf>) -> Result<()> {
    let source = Source::open(path)?;
    if matches!(source, Source::Bundle(_)) {
        bail!(
            "{} is an SDK already: install it with `compote sdk install`",
            path.display()
        );
    }
    let bundle = output.join(BUNDLE);
    let options = InstallOptions {
        path: path.to_owned(),
        slim: true,
        dry_run: false,
        toolset,
        verbose: false,
    };
    write_bundle(&source, &bundle, &options, arch)?;
    println!(
        "Built SDK at {}. You can install it with `compote sdk install`.",
        bundle.display()
    );
    Ok(())
}

/// Writes the SDK of `source` beside `bundle`, then puts it in its place; false for a dry run,
/// which writes nothing.
fn write_bundle(
    source: &Source,
    bundle: &Path,
    options: &InstallOptions,
    arch: Arch,
) -> Result<bool> {
    let start = Instant::now();
    let extract_options = extract::Options {
        dry_run: options.dry_run,
        flavor: if options.slim {
            Flavor::Slim
        } else {
            Flavor::Full
        },
        ..extract::Options::default()
    };
    if options.dry_run {
        let stats = read_source(source, bundle, &extract_options)?;
        report(&stats, start.elapsed().as_secs_f64(), options.verbose);
        return Ok(false);
    }
    refuse_overlap(source.path(), bundle)?;
    // The tools always are compote's own, or the user's: never those a bundle brings, which can
    // be another system's, or anything at all.
    let toolset = Toolset::find(options.toolset.as_deref(), arch.name())?;

    let new = Replacement::new(bundle)?;
    let stats = read_source(source, new.path(), &extract_options)?;
    report(&stats, start.elapsed().as_secs_f64(), options.verbose);
    toolset.install(&new.path().join("toolset"))?;
    if options.slim || source.is_slim() {
        std::fs::write(new.path().join(SLIM_MARKER), b"")?;
    }
    write_version(new.path())?;
    DarwinSdk::load(new.path().to_owned()).context("The SDK is incomplete")?;
    new.commit()?;
    Ok(true)
}

/// The new SDK is written beside the former, over what an interrupted install left there: the
/// source can be neither, nor hold the place it would be copied to.
fn refuse_overlap(source: &Path, bundle: &Path) -> Result<()> {
    let source = source.canonicalize()?;
    let parent = bundle.parent().context("The SDK has no parent directory")?;
    // The directory may not be there yet: its first parent that is.
    let absolute = std::path::absolute(parent)?;
    let existing = absolute.ancestors().find_map(|p| p.canonicalize().ok());
    if existing.is_some_and(|p| p.starts_with(&source)) {
        bail!("{} holds {}", source.display(), bundle.display());
    }
    for suffix in [".tmp", ".old"] {
        let leftover = parent.join(format!("{BUNDLE}{suffix}"));
        if leftover.canonicalize().is_ok_and(|p| source.starts_with(p)) {
            bail!(
                "{} is what an interrupted install left: compote removes it. Give Xcode.xip, \
                 Xcode.app or a darwin.xtoolsdk",
                source.display()
            );
        }
    }
    Ok(())
}

/// Extracts or copies the source's Xcode.app under `destination`.
fn read_source(
    source: &Source,
    destination: &Path,
    options: &extract::Options,
) -> Result<extract::Stats> {
    let room = |bytes| space::check(destination, bytes);
    let progress = |step: &str, read: u64, total: u64, end: bool| {
        use std::io::Write;
        print!("\r[{step}] {}%   ", read * 100 / total.max(1));
        if end {
            println!();
        }
        let _ = std::io::stdout().flush();
    };
    let app = match source {
        Source::Xip(xip) => {
            println!(
                "[Extracting] {} ({} threads)",
                xip.display(),
                options.threads
            );
            let stats = extract::extract(xip, destination, options, room, |pass, read, total| {
                let step = if pass == 1 { "Scanning" } else { "Extracting" };
                progress(step, read, total, pass == 1 && read == total);
            });
            println!();
            return stats;
        }
        Source::App(app) => app.clone(),
        Source::Bundle(bundle) => {
            let app = bundle.join("Xcode.app");
            if !app.canonicalize()?.starts_with(bundle.canonicalize()?) {
                bail!("The Xcode.app of {} is a link outside", bundle.display());
            }
            app
        }
    };
    println!("[Copying] {}", app.display());
    let stats = source::copy_app(&app, destination, options, room, |_, read, total| {
        progress("Copying", read, total, false);
    });
    println!();
    stats
}

fn write_version(bundle: &Path) -> Result<()> {
    let path = bundle.join(VERSION_FILE);
    let new = bundle.join(format!("{VERSION_FILE}.tmp"));
    std::fs::write(&new, format!("{SDK_VERSION}\n"))
        .and_then(|()| std::fs::rename(&new, &path))
        .with_context(|| format!("Could not write {}", path.display()))
}

/// Whether the SDK keeps the whole of Xcode's Contents/Developer, and can be updated in place.
pub fn is_full(bundle: &Path) -> bool {
    bundle.join("Xcode.app").is_dir()
        && bundle.join(VERSION_FILE).is_file()
        && !bundle.join(SLIM_MARKER).exists()
}

/// `compote sdk update`: gives a full SDK this version's tools and stamp. Its Xcode.app is
/// what a new install would extract, and does not move.
pub fn update(toolset: Option<&Path>) -> Result<()> {
    let bundle = bundle_path()?;
    if !bundle.is_dir() {
        bail!("Could not locate existing SDK; cannot perform update.");
    }
    if !is_full(&bundle) {
        bail!(
            "The installed SDK was built in 'slim' mode and cannot be updated in place. \
             Install a new copy with `compote sdk install`, or one that can be updated with \
             `compote sdk install --full`."
        );
    }
    DarwinSdk::load(bundle.clone()).context(
        "The installed SDK is incomplete: install a new copy with `compote sdk install`",
    )?;
    update_bundle(&bundle, &Toolset::find(toolset, Arch::Auto.name())?)?;
    println!("Updated SDK");
    status()
}

fn update_bundle(bundle: &Path, toolset: &Toolset) -> Result<()> {
    let new = Replacement::new(&bundle.join("toolset"))?;
    toolset.install(new.path())?;
    new.commit()?;
    write_version(bundle)
}

fn report(stats: &extract::Stats, seconds: f64, verbose: bool) {
    println!(
        "Read {} entries ({:.1} GB) in {seconds:.0} s; kept {} files ({:.2} GB), {} directories, {} symlinks, {} hard links",
        stats.entries,
        stats.archive_bytes as f64 / 1e9,
        stats.files,
        stats.bytes as f64 / 1e9,
        stats.directories,
        stats.symlinks,
        stats.hard_links,
    );
    if stats.kept_aside > 0 {
        println!(
            "{} hard-linked files left out of the SDK were read for the {} links in it",
            stats.kept_aside, stats.hard_links
        );
    }
    if stats.symlinks_copied > 0 {
        println!(
            "{} symlinks could not be created and were copied (enable Developer Mode on Windows to keep them as symlinks)",
            stats.symlinks_copied
        );
    }
    let shown = if verbose { usize::MAX } else { 10 };
    let list = |title: &str, items: &[String]| {
        if items.is_empty() {
            return;
        }
        println!("{title} ({}):", items.len());
        for item in items.iter().take(shown) {
            println!("  {item}");
        }
        if items.len() > shown {
            println!("  ... (--verbose lists them all)");
        }
    };
    let skipped: Vec<String> = stats
        .symlinks_skipped
        .iter()
        .map(|(name, why)| format!("{name}: {why}"))
        .collect();
    list("Symlinks left out", &skipped);
    list(
        if cfg!(windows) {
            "Left out, names not valid on Windows"
        } else {
            "Names not valid on Windows"
        },
        &stats.invalid_names,
    );
    list("Paths differing only by case", &stats.case_collisions);
    list(
        "Files with a hard-link placeholder instead of data",
        &stats.placeholders,
    );
}

pub fn status() -> Result<()> {
    let bundle = bundle_path()?;
    if !bundle.is_dir() {
        println!("Not installed");
        return Ok(());
    }
    let version = std::fs::read_to_string(bundle.join(VERSION_FILE))
        .map(|v| v.trim().to_owned())
        .unwrap_or_else(|_| "develop".into());
    let flavor = if version == "develop" {
        "legacy"
    } else if is_full(&bundle) {
        "normal (full)"
    } else {
        "slim"
    };
    println!("Darwin SDK is installed");
    println!("  Path: {}", bundle.display());
    println!("  Flavor: {flavor}");
    println!("  Version: {version}");
    if let Some(xcode) = xcode_version(&bundle.join("Xcode.app/Contents/version.plist")) {
        println!("  Xcode: {xcode}");
    }
    match DarwinSdk::load(bundle.clone()) {
        Ok(sdk) => {
            println!("  iOS SDK: {} ({})", sdk.canonical_name, sdk.sdk_build);
            match sdk.watch() {
                Ok(Some(w)) => println!("  watchOS SDK: {} ({})", w.canonical_name, w.sdk_build),
                Ok(None) => println!("  watchOS SDK: not installed"),
                Err(error) => println!("  watchOS SDK: unreadable ({error:#})"),
            }
        }
        Err(error) => println!("  iOS SDK: unreadable ({error:#})"),
    }
    let bin = bundle.join("toolset").join("bin");
    let exe = std::env::consts::EXE_SUFFIX;
    let linker = bin.join(format!("ld64.lld{exe}"));
    println!(
        "  Linker: {}",
        if linker.is_file() {
            linker.display().to_string()
        } else {
            if is_full(&bundle) {
                "missing (run `compote sdk update`)".into()
            } else {
                "missing (reinstall the SDK)".to_owned()
            }
        }
    );
    let macros = bin.join(format!("OpenAppleMacrosServer{exe}"));
    println!(
        "  Apple macros (#Preview, ...): {}",
        if macros.is_file() {
            "OpenAppleMacrosServer"
        } else {
            "not available"
        }
    );
    Ok(())
}

fn xcode_version(path: &Path) -> Option<String> {
    let dict = plist::Value::from_file(path).ok()?.into_dictionary()?;
    let short = dict.get("CFBundleShortVersionString")?.as_string()?;
    let build = dict
        .get("ProductBuildVersion")
        .and_then(|b| b.as_string())
        .unwrap_or("?");
    Some(format!("{short} ({build})"))
}

pub fn remove() -> Result<()> {
    let bundle = bundle_path()?;
    if !bundle.is_dir() {
        bail!("Cannot remove SDK: no Darwin SDK installed");
    }
    swap::remove_all(&bundle)?;
    println!("Uninstalled SDK");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::sdk::tests::fake_sdk;

    const EXE: &str = std::env::consts::EXE_SUFFIX;

    /// A toolset directory whose linker holds `contents`.
    fn toolset(root: &Path, contents: &str) -> PathBuf {
        let directory = root.join(format!("tools-{contents}"));
        std::fs::create_dir_all(directory.join("bin")).unwrap();
        std::fs::write(directory.join(format!("bin/ld64.lld{EXE}")), contents).unwrap();
        directory
    }

    fn options(path: &Path, slim: bool, toolset: &Path) -> InstallOptions {
        InstallOptions {
            path: path.to_owned(),
            slim,
            dry_run: false,
            toolset: Some(toolset.to_owned()),
            verbose: false,
        }
    }

    fn write(options: &InstallOptions, bundle: &Path) -> Result<bool> {
        write_bundle(&Source::open(&options.path)?, bundle, options, Arch::Auto)
    }

    fn linker(bundle: &Path) -> String {
        std::fs::read_to_string(bundle.join(format!("toolset/bin/ld64.lld{EXE}"))).unwrap()
    }

    const EXTRA: &str = "Xcode.app/Contents/Developer/usr/bin/extra";

    #[test]
    fn builds_installs_and_updates() {
        let dir = tempfile::tempdir().unwrap();
        let app = fake_sdk(&dir.path().join("source"))
            .bundle
            .join("Xcode.app");
        let extra = dir.path().join("source").join(BUNDLE).join(EXTRA);
        std::fs::create_dir_all(extra.parent().unwrap()).unwrap();
        std::fs::write(&extra, "x").unwrap();
        let (one, two) = (toolset(dir.path(), "one"), toolset(dir.path(), "two"));

        // Built slim from Xcode.app, then installed.
        let out = dir.path().join("out");
        build(&app, &out, Arch::Auto, Some(one.clone())).unwrap();
        let built = out.join(BUNDLE);
        assert!(built.join(SLIM_MARKER).is_file());
        assert!(!built.join(EXTRA).exists());
        assert_eq!(
            std::fs::read_to_string(built.join(VERSION_FILE)).unwrap(),
            format!("{SDK_VERSION}\n")
        );
        assert!(build(&built, &out, Arch::Auto, Some(one.clone())).is_err());
        let bundle = dir.path().join("config").join(BUNDLE);
        // The tools of the bundle are not the ones that get to run.
        assert!(write(&options(&built, false, &two), &bundle).unwrap());
        assert!(!is_full(&bundle));
        assert_eq!(linker(&bundle), "two");

        // Full from Xcode.app, in its place, then updated.
        assert!(write(&options(&app, false, &one), &bundle).unwrap());
        assert!(is_full(&bundle) && bundle.join(EXTRA).is_file());
        std::fs::write(bundle.join(VERSION_FILE), "epoch=5\n").unwrap();
        update_bundle(
            &bundle,
            &Toolset::find(Some(&two), Arch::Auto.name()).unwrap(),
        )
        .unwrap();
        assert_eq!(linker(&bundle), "two");
        assert!(is_full(&bundle) && bundle.join(EXTRA).is_file());
        assert_eq!(
            std::fs::read_to_string(bundle.join(VERSION_FILE)).unwrap(),
            format!("{SDK_VERSION}\n")
        );

        // And made slim from itself.
        assert!(write(&options(&bundle, true, &one), &bundle).unwrap());
        assert!(!is_full(&bundle) && !bundle.join(EXTRA).exists());
        assert_eq!(
            std::fs::read_dir(dir.path().join("config"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn a_failure_leaves_the_former_sdk() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = fake_sdk(dir.path()).bundle;
        std::fs::write(bundle.join(VERSION_FILE), "former").unwrap();
        let former = toolset(dir.path(), "former");
        update_bundle(&bundle, &Toolset::find(Some(&former), "").unwrap()).unwrap();
        let usable = || {
            assert!(DarwinSdk::load(bundle.clone()).is_ok());
            assert_eq!(linker(&bundle), "former");
            assert_eq!(
                std::fs::read_dir(dir.path())
                    .unwrap()
                    .filter(|e| {
                        let name = e.as_ref().unwrap().file_name();
                        name.to_string_lossy().starts_with(BUNDLE)
                    })
                    .count(),
                1
            );
        };

        // An Xcode without the iOS SDK.
        let empty = dir.path().join("Xcode.app");
        std::fs::create_dir_all(empty.join("Contents/Developer")).unwrap();
        assert!(write(&options(&empty, false, &former), &bundle).is_err());
        usable();
        // A xip cut short.
        let xip = dir.path().join("Xcode.xip");
        let data = extract::tests::sample_xip();
        std::fs::write(&xip, &data[..data.len() - 300]).unwrap();
        assert!(write(&options(&xip, false, &former), &bundle).is_err());
        usable();
        // A toolset without a linker, for an install and for an update.
        let no_linker = dir.path().join("no-linker");
        std::fs::create_dir_all(&no_linker).unwrap();
        assert!(write(&options(&bundle, false, &no_linker), &bundle).is_err());
        usable();
        let toolset = Toolset::find(Some(&no_linker), "").unwrap();
        assert!(update_bundle(&bundle, &toolset).is_err());
        usable();
        assert!(!bundle.join("toolset.tmp").exists());
    }

    #[test]
    fn refuses_a_source_it_would_write_in() {
        let dir = tempfile::tempdir().unwrap();
        let app = fake_sdk(dir.path()).bundle.join("Xcode.app");
        let tools = toolset(dir.path(), "x");
        for out in ["", "Contents/new/deeper"] {
            assert!(build(&app, &app.join(out), Arch::Auto, Some(tools.clone())).is_err());
        }
        assert!(!app.join("Contents/new").exists());
        // What an interrupted install left is removed first: it can't be the source.
        let bundle = dir.path().join(BUNDLE);
        let left = dir.path().join(format!("{BUNDLE}.tmp"));
        std::fs::rename(&bundle, &left).unwrap();
        assert!(write(&options(&left, false, &tools), &bundle).is_err());
        assert!(left.join("Xcode.app").is_dir());
    }

    #[test]
    fn a_dry_run_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let app = fake_sdk(&dir.path().join("source"))
            .bundle
            .join("Xcode.app");
        let bundle = dir.path().join("config").join(BUNDLE);
        let mut options = options(&app, false, dir.path());
        options.dry_run = true;
        assert!(!write(&options, &bundle).unwrap());
        assert!(!dir.path().join("config").exists());
    }
}
