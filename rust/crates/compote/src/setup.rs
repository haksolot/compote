//! `compote setup`: installs compote's Swift toolchain where it downloads one, logs in with
//! Apple if needed, then makes sure the Darwin SDK is installed, as the Swift implementation's
//! `SetupOperation` (`AuthOperation` then `EnsureSDKOperation`).

use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::auth::token::{self, Loaded};
use crate::doctor::{self, Status};
use crate::toolchain;

/// `quiet` is how `compote new` runs it: silent about what is already done.
/// `accept_msvc_license` is `--accept-msvc-license`.
pub fn run(quiet: bool, accept_msvc_license: bool) -> Result<()> {
    // First: it may ask for a password, and what follows takes minutes.
    #[cfg(target_os = "linux")]
    ensure_usb(quiet)?;
    ensure_swift(quiet)?;
    ensure_msvc(quiet, accept_msvc_license)?;
    prerequisites(quiet);
    ensure_login(quiet)?;
    ensure_sdk(quiet)
}

/// compote's own Swift toolchain, downloaded and checked if it is not installed, on the hosts
/// swift.org builds one for (ADR-4d50). `COMPOTE_SWIFT` is the user's choice and is left as is.
fn ensure_swift(quiet: bool) -> Result<()> {
    if std::env::var_os("COMPOTE_SWIFT").is_some() || toolchain::pin_for_host().is_err() {
        return Ok(());
    }
    if toolchain::installed().is_some() {
        if !quiet {
            println!("Swift {} is installed.", toolchain::VERSION);
        }
        return Ok(());
    }
    // compote's own is not there: this is the one on the PATH.
    toolchain::ensure(doctor::swift_version(&toolchain::resolve()).as_deref())?;
    println!();
    Ok(())
}

/// On Windows with compote's toolchain: Microsoft's C runtime and Windows SDK pieces, downloaded
/// only when the user confirms a Visual Studio licence (ADR-66f3). Declined, nothing is
/// downloaded and setup goes on, naming Visual Studio Build Tools.
fn ensure_msvc(quiet: bool, accept: bool) -> Result<()> {
    let compote_toolchain = std::env::var_os("COMPOTE_SWIFT").is_none()
        && matches!(toolchain::pin_for_host(), Ok(toolchain::Pin::Windows));
    if !compote_toolchain {
        return Ok(());
    }
    if toolchain::msvc::installed().is_some() {
        if !quiet {
            println!("Microsoft's C runtime and Windows SDK are installed.");
        }
        return Ok(());
    }
    if toolchain::msvc::consent(accept)? {
        toolchain::msvc::install()?;
        println!("Microsoft's C runtime and Windows SDK are installed.\n");
    } else {
        println!("{}\n", toolchain::msvc::declined());
    }
    Ok(())
}

/// The permission to use iPhones over USB, unless usbmuxd runs: it holds them already.
#[cfg(target_os = "linux")]
fn ensure_usb(quiet: bool) -> Result<()> {
    if doctor::usbmuxd_socket().exists() {
        return Ok(());
    }
    crate::udev::ensure(quiet)
}

/// What compote needs beside it and does not install: usbmuxd on macOS, or Apple's USB driver on
/// Windows, and Swift where
/// compote downloads none (macOS, or a Linux distribution swift.org does not build for).
fn prerequisites(quiet: bool) {
    let mut checks = vec![doctor::usbmuxd_check()];
    if std::env::var_os("COMPOTE_SWIFT").is_some() || toolchain::pin_for_host().is_err() {
        checks.insert(0, doctor::swift_check());
    }
    let missing: Vec<_> = checks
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
    crate::login(&config, crate::LoginOptions::default())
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
        if crate::sdk::is_full(&bundle)
            && crate::build::sdk::DarwinSdk::load(bundle.clone()).is_ok()
        {
            println!("Darwin SDK is incomplete: updating it.\n");
            return crate::sdk::update(None);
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
        path: expand_tilde(&path),
        slim: true,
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
