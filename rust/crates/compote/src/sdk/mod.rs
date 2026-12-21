//! `compote sdk`: installs the Darwin SDK from Xcode.xip into `<config>/darwin.xtoolsdk`,
//! the slim layout of the Swift implementation's `SDKBuilder`, extracted natively.

pub mod cpio;
pub mod extract;
pub mod filter;
pub mod llvm;
pub mod macros;
pub mod pbzx;
pub mod toolset;
pub mod xar;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};

use crate::build::sdk::{DarwinSdk, persistent_directory};

/// Version stamp of SDKs built here; the Swift implementation writes
/// `epoch=6,darwinTools=1.1.0,oam=1.4.1` for the bundles it builds.
pub const SDK_VERSION: &str = "epoch=6,builder=rust";
const BUNDLE: &str = "darwin.xtoolsdk";

pub fn bundle_path() -> Result<PathBuf> {
    Ok(persistent_directory()?.join(BUNDLE))
}

pub struct InstallOptions {
    pub xip: PathBuf,
    pub dry_run: bool,
    /// A directory with `bin/ld64.lld` (and optionally `bin/OpenAppleMacrosServer` and
    /// `plugins/`) to use as the toolset instead of the installed Swift toolchain's.
    pub toolset: Option<PathBuf>,
    /// List every path left out, not only the first ones.
    pub verbose: bool,
}

pub fn install(options: &InstallOptions) -> Result<()> {
    let start = Instant::now();
    let config = persistent_directory()?;
    let extract_options = extract::Options {
        dry_run: options.dry_run,
        ..extract::Options::default()
    };
    // The toolset is found before the long extraction, so that a missing linker fails fast.
    let toolset = match &options.toolset {
        Some(dir) => toolset::Source::Directory(dir.clone()),
        None => toolset::Source::find()?,
    };
    // Likewise compote's OpenAppleMacrosServer for this host, when its release is pinned; a
    // --toolset directory brings its own.
    let macros = match (&options.toolset, macros::for_host()) {
        (None, Some(archive)) if !options.dry_run => Some(macros::ensure(archive)?),
        _ => None,
    };

    let staging = config.join(format!("{BUNDLE}.tmp"));
    if !options.dry_run {
        std::fs::create_dir_all(&config)
            .with_context(|| format!("Could not create {}", config.display()))?;
        if staging.symlink_metadata().is_ok() {
            std::fs::remove_dir_all(&staging)
                .with_context(|| format!("Could not remove {}", staging.display()))?;
        }
        std::fs::create_dir_all(&staging)?;
    }

    println!(
        "[Extracting] {} ({} threads)",
        options.xip.display(),
        extract_options.threads
    );
    let result = extract::extract(
        &options.xip,
        &staging,
        &extract_options,
        |pass, read, total| {
            use std::io::Write;
            let step = if pass == 1 { "Scanning" } else { "Extracting" };
            print!("\r[{step}] {}%   ", read * 100 / total.max(1));
            if pass == 1 && read == total {
                println!();
            }
            let _ = std::io::stdout().flush();
        },
    );
    println!();
    let stats = match result {
        Ok(stats) => stats,
        Err(error) => {
            if !options.dry_run {
                let _ = std::fs::remove_dir_all(&staging);
            }
            return Err(error);
        }
    };
    report(&stats, start.elapsed().as_secs_f64(), options.verbose);
    if options.dry_run {
        return Ok(());
    }

    let finish = || -> Result<DarwinSdk> {
        toolset.install(&staging.join("toolset"))?;
        if let Some(dir) = &macros {
            macros::install(dir, &staging.join("toolset"))?;
        }
        std::fs::write(staging.join("slim-marker"), b"")?;
        std::fs::write(
            staging.join("darwin-sdk-version.txt"),
            format!("{SDK_VERSION}\n"),
        )?;
        DarwinSdk::load(staging.clone()).context("The extracted SDK is incomplete")
    };
    if let Err(error) = finish() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }

    let bundle = config.join(BUNDLE);
    if bundle.symlink_metadata().is_ok() {
        println!("Removing the existing SDK...");
        std::fs::remove_dir_all(&bundle)
            .with_context(|| format!("Could not remove {}", bundle.display()))?;
    }
    std::fs::rename(&staging, &bundle)
        .with_context(|| format!("Could not move the SDK to {}", bundle.display()))?;
    println!(
        "Installed the Darwin SDK at {} in {:.0} s",
        bundle.display(),
        start.elapsed().as_secs_f64()
    );
    status()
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
    let version = std::fs::read_to_string(bundle.join("darwin-sdk-version.txt"))
        .map(|v| v.trim().to_owned())
        .unwrap_or_else(|_| "develop".into());
    let flavor = if version == "develop" {
        "legacy"
    } else if bundle.join("Xcode.app").is_dir() && !bundle.join("slim-marker").exists() {
        "normal"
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
        Ok(sdk) => println!("  iOS SDK: {} ({})", sdk.canonical_name, sdk.sdk_build),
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
            "missing (reinstall the SDK)".into()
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
    std::fs::remove_dir_all(&bundle)
        .with_context(|| format!("Could not remove {}", bundle.display()))?;
    println!("Uninstalled SDK");
    Ok(())
}
