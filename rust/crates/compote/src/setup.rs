//! `compote setup`: logs in with Apple if needed, then makes sure the Darwin SDK is installed,
//! as the Swift implementation's `SetupOperation` (`AuthOperation` then `EnsureSDKOperation`).

use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::auth::token::{self, Loaded};
use crate::doctor::{self, Status};

/// `quiet` is how `compote new` runs it: silent about what is already done.
pub fn run(quiet: bool) -> Result<()> {
    prerequisites(quiet);
    ensure_login(quiet)?;
    ensure_sdk(quiet)
}

/// What compote needs beside it to build: the Swift toolchain and usbmuxd. compote setup
/// only names what is missing here; installing them is TASK-a8cd and TASK-5f31, whose work
/// goes in this function.
fn prerequisites(quiet: bool) {
    let missing: Vec<_> = [doctor::swift_check(), doctor::usbmuxd_check()]
        .into_iter()
        .filter(|c| c.status != Status::Ok)
        .collect();
    if quiet || missing.is_empty() {
        return;
    }
    let report = doctor::Report::new(doctor::Style::current());
    println!("Missing prerequisites (compote setup does not install them yet):");
    for check in &missing {
        println!("{}", report.format(check));
    }
    println!();
}

/// `compote auth`, unless a valid login is saved.
fn ensure_login(quiet: bool) -> Result<()> {
    let config = crate::paths::config_directory()?;
    if let Loaded::Xcode(t) = token::load(&config)?
        && !t.is_expired()
    {
        if !quiet {
            println!("Logged in.");
            crate::print_login(&t);
        }
        return Ok(());
    }
    crate::login(&config, None)
}

/// The Darwin SDK: nothing to do when one is installed and complete; otherwise asks for
/// Xcode.xip and installs it, as `compote sdk install` does.
fn ensure_sdk(quiet: bool) -> Result<()> {
    let bundle = crate::sdk::bundle_path()?;
    if bundle.is_dir() {
        let versioned = bundle.join("darwin-sdk-version.txt").is_file();
        let complete = crate::build::sdk::DarwinSdk::load(bundle.clone()).is_ok()
            && bundle
                .join("toolset/bin")
                .join(format!("ld64.lld{}", std::env::consts::EXE_SUFFIX))
                .is_file();
        if versioned && complete {
            if !quiet {
                println!("Darwin SDK is up to date.");
            }
            return Ok(());
        }
        if versioned {
            println!("Darwin SDK is incomplete: reinstalling it.\n");
        } else {
            println!(
                "Darwin SDK is incompatible: built with an older version of xtool.\n\n\
                 Requesting re-install. This is a one-time rebuild; after this,\n\
                 compote will be able to resolve incompatibilities automatically.\n"
            );
        }
    } else {
        println!("Now generating the Darwin SDK.\n");
    }

    println!("Please download Xcode from http://developer.apple.com/download/all/?q=Xcode");
    println!("and enter the path to the downloaded Xcode.xip.\n");
    let path = crate::prompt("Path to Xcode.xip: ")?;
    if path.is_empty() {
        bail!("No path given to Xcode.xip.");
    }
    crate::sdk::install(&crate::sdk::InstallOptions {
        xip: expand_tilde(&path),
        dry_run: false,
        toolset: None,
        verbose: false,
    })
}

/// `~/x` to `<home>/x`, as Swift's `expandingTildeInPath`. Surrounding quotes, which a path
/// dragged into a Windows terminal carries, are dropped.
fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim().trim_matches('"');
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tilde_and_drops_quotes() {
        assert_eq!(
            expand_tilde("\"C:\\x\\Xcode.xip\""),
            PathBuf::from("C:\\x\\Xcode.xip")
        );
        assert_eq!(
            expand_tilde("/tmp/Xcode.xip"),
            PathBuf::from("/tmp/Xcode.xip")
        );
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            assert_eq!(
                expand_tilde("~/Xcode.xip"),
                PathBuf::from(home).join("Xcode.xip")
            );
        }
    }
}
