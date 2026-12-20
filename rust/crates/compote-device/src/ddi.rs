//! The personalized developer disk image that iOS 17+ needs to launch apps.
//!
//! Xcode downloads it separately from Xcode.xip, so compote fetches Apple's files from the
//! DeveloperDiskImage repository (MIT) at a pinned commit and checks their SHA-256 (ADR-3c99),
//! into the folder the Swift implementation uses: `<compote cache>/ddi/iOS-<build>`. The
//! device only mounts the image with a signature Apple's server issues for that device,
//! which covers the image's digest: a modified image would be refused anyway.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub const BUILD: &str = "27B52";
const COMMIT: &str = "a9ae4c1c47105d195d860badf04c0e2a835b99d8";
const FILES: [(&str, &str); 3] = [
    (
        "BuildManifest.plist",
        "3c4eee2be4a0a853044dc32dbbd62699302b1dfd317aaf4f1cf36368b7639bb0",
    ),
    (
        "Image.dmg",
        "0de55b0ccde9d5790c9c9f4e1a413225443fce7ea75acb503aca11e7d8156646",
    ),
    (
        "Image.dmg.trustcache",
        "f0fb56da2829f69b8aae113584349635738e68d77c82a726ed72040890f16bf4",
    ),
];

/// compote's cache root, as the Swift implementation computes it:
/// `$COMPOTE_TMPDIR/sh.compote` when set, `~/Library/Caches/sh.compote` on macOS,
/// `%LOCALAPPDATA%\sh.compote` on Windows, `$XDG_CACHE_HOME/compote` or `~/.cache/compote`.
pub fn cache_directory() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(tmp) = env("COMPOTE_TMPDIR").or_else(|| env("XTL_TMPDIR")) {
        return Some(PathBuf::from(tmp).join("sh.compote"));
    }
    if cfg!(target_os = "macos") {
        return env("HOME").map(|home| PathBuf::from(home).join("Library/Caches/sh.compote"));
    }
    if cfg!(windows) {
        return env("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("sh.compote"));
    }
    if let Some(xdg) = env("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Some(xdg.join("compote"));
    }
    env("HOME").map(|home| PathBuf::from(home).join(".cache/compote"))
}

/// Where the pinned image is kept.
pub fn directory() -> Result<PathBuf> {
    Ok(cache_directory()
        .context("Cannot locate compote's cache directory (no HOME)")?
        .join("ddi")
        .join(format!("iOS-{BUILD}")))
}

fn url(name: &str) -> String {
    format!(
        "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/{COMMIT}/\
         PersonalizedImages/Xcode_iOS_DDI_Personalized/{name}"
    )
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `data` is the pinned `name`.
fn matches_pin(name: &str, data: &[u8]) -> bool {
    FILES
        .iter()
        .any(|(file, hash)| *file == name && sha256_hex(data) == *hash)
}

/// Returns the folder holding the image, downloading what is missing or does not match its
/// pin first (about 17 MB). Blocking: call it off the async runtime.
pub fn ensure() -> Result<PathBuf> {
    let directory = directory()?;
    ensure_in(&directory, download)?;
    Ok(directory)
}

fn download(name: &str) -> Result<Vec<u8>> {
    let mut response = ureq::get(&url(name))
        .call()
        .with_context(|| format!("Could not download {name} of the developer disk image"))?;
    Ok(response
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()?)
}

fn ensure_in(directory: &Path, fetch: impl Fn(&str) -> Result<Vec<u8>>) -> Result<()> {
    let missing: Vec<&str> = FILES
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| {
            std::fs::read(directory.join(name))
                .map(|data| !matches_pin(name, &data))
                .unwrap_or(true)
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(directory)
        .with_context(|| format!("Could not create {}", directory.display()))?;
    eprintln!("Downloading the developer disk image (17 MB, once)...");
    for name in missing {
        let data = fetch(name)?;
        if !matches_pin(name, &data) {
            bail!("The downloaded {name} doesn't match its expected checksum.");
        }
        // Written through a temporary file, so an interrupted download is never taken
        // for a complete one.
        let target = directory.join(name);
        let partial = directory.join(format!("{name}.part"));
        std::fs::write(&partial, &data)
            .with_context(|| format!("Could not write {}", partial.display()))?;
        std::fs::rename(&partial, &target)
            .with_context(|| format!("Could not write {}", target.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn rejects_a_file_that_does_not_match_its_pin() {
        let dir = tempfile::tempdir().unwrap();
        let error = ensure_in(dir.path(), |_| Ok(b"tampered".to_vec())).unwrap_err();
        assert!(error.to_string().contains("expected checksum"), "{error}");
        assert!(!dir.path().join("BuildManifest.plist").exists());
    }

    #[test]
    fn stops_at_the_first_failed_download() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Image.dmg"), b"wrong").unwrap();
        let asked = RefCell::new(vec![]);
        let _ = ensure_in(dir.path(), |name| {
            asked.borrow_mut().push(name.to_owned());
            bail!("offline")
        });
        assert_eq!(asked.borrow().as_slice(), ["BuildManifest.plist"]);
    }

    /// Downloads the real image (17 MB): `cargo test -p compote-device -- --ignored ddi`.
    #[test]
    #[ignore = "downloads 17 MB from GitHub"]
    fn downloads_the_pinned_image() {
        let dir = tempfile::tempdir().unwrap();
        ensure_in(dir.path(), download).unwrap();
        for (name, _) in FILES {
            let data = std::fs::read(dir.path().join(name)).unwrap();
            assert!(matches_pin(name, &data), "{name}");
        }
        // Everything matches now: nothing is fetched again.
        ensure_in(dir.path(), |name| panic!("fetched {name} again")).unwrap();
    }

    #[test]
    fn urls_point_at_the_pinned_commit() {
        assert!(url("Image.dmg").contains(COMMIT));
        assert!(url("Image.dmg").ends_with("/Xcode_iOS_DDI_Personalized/Image.dmg"));
    }
}
