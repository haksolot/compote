//! The Apple assets of the pinned build: where they are cached and how they are verified.
//!
//! The files are the ones swift-anisette extracts from Apple's restore image, in the
//! same folder (`<cache>/anisette/<cacheName>`), so both implementations share one
//! cache. Nothing is accepted unless its size and SHA-256 match `profile.json`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::profile::{Configuration, PinnedAsset};

/// Lower-case hexadecimal SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The assets the pinned build needs, with their sizes and hashes.
pub fn pinned_assets() -> &'static [PinnedAsset] {
    &Configuration::get().build.assets
}

/// The folder, under the cache root, that holds the pinned build's assets.
pub fn cache_name() -> &'static str {
    &Configuration::get().build.cache_name
}

/// compote's cache root, as the Swift implementation computes it:
/// `$COMPOTE_TMPDIR/sh.compote` when set, `$XDG_CACHE_HOME/compote` or `~/.cache/compote`
/// on Linux, `~/Library/Caches/sh.compote` on macOS, `%LOCALAPPDATA%\sh.compote` on Windows.
pub fn compote_cache_directory() -> Option<PathBuf> {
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

/// `<compote cache>/anisette`, the directory swift-anisette is configured with.
pub fn default_anisette_directory() -> Option<PathBuf> {
    compote_cache_directory().map(|dir| dir.join("anisette"))
}

/// Checks one asset's bytes against its pin.
pub fn verify(asset: &PinnedAsset, data: &[u8]) -> Result<()> {
    if data.len() as u64 != asset.size {
        return Err(Error::new(format!(
            "Apple asset {} has {} bytes, expected {}",
            asset.name,
            data.len(),
            asset.size
        )));
    }
    let hash = sha256_hex(data);
    if hash != asset.hash {
        return Err(Error::new(format!(
            "Apple asset {} failed integrity verification (SHA-256 {hash}, expected {})",
            asset.name, asset.hash
        )));
    }
    Ok(())
}

/// Reads and verifies every pinned asset in `directory`, the folder named
/// [`cache_name`] itself.
pub fn read_assets(directory: &Path) -> Result<HashMap<String, Vec<u8>>> {
    let mut assets = HashMap::new();
    for asset in pinned_assets() {
        let path = directory.join(&asset.name);
        let data = fs::read(&path).map_err(|error| {
            Error::new(format!(
                "Apple asset {} is missing from {}: {error}",
                asset.name,
                directory.display()
            ))
        })?;
        verify(asset, &data)?;
        assets.insert(asset.name.clone(), data);
    }
    touch_last_used(directory);
    Ok(assets)
}

/// Marks the folder as used, as swift-anisette does, so its cache pruning keeps it.
fn touch_last_used(directory: &Path) {
    let marker = directory.join(".last-used");
    if let Ok(file) = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&marker)
    {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(data: &[u8]) -> PinnedAsset {
        PinnedAsset {
            name: "file".into(),
            size: data.len() as u64,
            hash: sha256_hex(data),
        }
    }

    #[test]
    fn the_profile_pins_every_asset_by_size_and_sha256() {
        let names: Vec<_> = pinned_assets().iter().map(|a| a.name.as_str()).collect();
        for name in [
            "AppleMediaServices",
            "CoreFP",
            "CoreFP.icxs",
            "FairPlayIOKit",
            "adid",
            "commerce",
            "fairplayd",
        ] {
            assert!(names.contains(&name), "{name} is not pinned");
        }
        for asset in pinned_assets() {
            assert!(asset.size > 0);
            assert_eq!(asset.hash.len(), 64);
            assert!(
                asset
                    .hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
        }
        assert_eq!(cache_name(), "apple-assets-macos-27-26B131-arm64-v1");
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn verify_accepts_only_the_pinned_bytes() {
        let data = b"apple bytes".to_vec();
        assert!(verify(&pin(&data), &data).is_ok());
        let mut tampered = data.clone();
        tampered[0] ^= 1;
        let error = verify(&pin(&data), &tampered).unwrap_err();
        assert!(error.to_string().contains("integrity"), "{error}");
        let error = verify(&pin(&data), &data[1..]).unwrap_err();
        assert!(error.to_string().contains("bytes, expected"), "{error}");
    }

    #[test]
    fn read_assets_refuses_a_missing_or_tampered_folder() {
        let directory = tempfile::tempdir().unwrap();
        let error = read_assets(directory.path()).unwrap_err();
        assert!(error.to_string().contains("is missing"), "{error}");
        for asset in pinned_assets() {
            fs::write(directory.path().join(&asset.name), b"not the pinned file").unwrap();
        }
        let error = read_assets(directory.path()).unwrap_err();
        assert!(error.to_string().contains("expected"), "{error}");
    }
}
