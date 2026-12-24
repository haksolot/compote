//! Downloads the pinned Apple assets from the macOS restore image (swift-anisette's
//! `AssetInstaller`). The 25 GB image is never downloaded whole: its ZIP directory,
//! the encrypted disk images' headers and the blocks of the needed files are read
//! with HTTP range requests, and each extracted file is checked against its pinned
//! size and SHA-256 before it is written.

mod aea;
mod apfs;
mod codec;
mod dyld;
mod extract;
mod file;
mod http;
mod im4p;
mod lzbitmap;
mod zip;

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

use crate::assets::verify;
use crate::error::{Error, Result, require};
use crate::profile::{Configuration, PinnedAsset};

use aea::AeaFile;
use apfs::ApfsTree;
use file::{AssetFile, DataCache};
use http::HttpClient;
use zip::RestoreArchive;

/// Framework files on the system volume; every one but `.icxs` is a universal binary
/// whose arm64e slice is kept.
const FRAMEWORK_PATHS: [&str; 5] = [
    "/System/Library/PrivateFrameworks/CoreADI.framework/Versions/A/adid",
    "/System/Library/PrivateFrameworks/CommerceKit.framework/Versions/A/Resources/commerce",
    "/System/Library/PrivateFrameworks/CoreFP.framework/Versions/A/CoreFP",
    "/System/Library/PrivateFrameworks/CoreFP.framework/Versions/A/Resources/CoreFP.icxs",
    "/System/Library/PrivateFrameworks/CoreFP.framework/Versions/A/fairplayd",
];

/// What an installation did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallReport {
    /// The assets written, by name; empty when every asset was already valid.
    pub installed: Vec<String>,
    /// Bytes received from Apple's servers.
    pub downloaded: u64,
    /// HTTP requests sent, retries included.
    pub requests: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct Member {
    name: String,
    compressed: u64,
    size: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Volume {
    member: Member,
    filesystem_size: u64,
}

/// Where the pinned build's files are in its restore image.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreImage {
    #[serde(rename = "restoreImageURL")]
    url: String,
    #[serde(rename = "restoreImageSize")]
    size: u64,
    system: Volume,
    shared_cache: Volume,
    kernel_cache: Member,
}

fn restore_image() -> Result<RestoreImage> {
    #[derive(Deserialize)]
    struct Profile {
        build: RestoreImage,
    }
    let profile: Profile = serde_json::from_str(include_str!("../profile.json"))
        .map_err(|e| Error::new(format!("Invalid pinned restore image: {e}")))?;
    Ok(profile.build)
}

/// Fetches into `directory` (the folder named [`crate::cache_name`]) every pinned
/// asset that is missing or does not match its pin, from Apple's restore image.
/// Takes a few minutes and some hundreds of megabytes of range requests.
pub fn install_assets(directory: &Path) -> Result<InstallReport> {
    let pins = &Configuration::get().build.assets;
    let missing: HashMap<&str, &PinnedAsset> = pins
        .iter()
        .filter(|pin| {
            fs::read(directory.join(&pin.name))
                .map(|data| verify(pin, &data).is_err())
                .unwrap_or(true)
        })
        .map(|pin| (pin.name.as_str(), pin))
        .collect();
    if missing.is_empty() {
        return Ok(InstallReport::default());
    }
    crate::not_in_a_test()?;
    let image = restore_image()?;
    let http = HttpClient::new();
    let archive = RestoreArchive::open(remote_file(&http, &image.url, image.size))?;
    let frameworks: Vec<&str> = FRAMEWORK_PATHS
        .iter()
        .copied()
        .filter(|path| missing.contains_key(file_name(path)))
        .collect();
    let write = |name: &str, data: Vec<u8>| -> Result<String> {
        let pin = missing
            .get(name)
            .ok_or_else(|| Error::new("Unknown Apple asset"))?;
        verify(pin, &data).map_err(|error| {
            Error::new(format!(
                "{error}: Apple asset {name} extracted from {} does not match the pinned build. \
                 Retry once; if it fails again, update the pinned build",
                file_name(&image.url)
            ))
        })?;
        write_private(&directory.join(name), &data)?;
        Ok(name.to_owned())
    };
    let results: Vec<Result<Vec<String>>> = std::thread::scope(|scope| {
        let mut tasks = vec![];
        if !frameworks.is_empty() {
            tasks.push(scope.spawn(|| {
                let tree = volume(&archive, &image.system, &http)?;
                let mut written = vec![];
                for path in &frameworks {
                    written.push(write(file_name(path), framework(path, &tree)?)?);
                }
                Ok(written)
            }));
        }
        if missing.contains_key("AppleMediaServices") {
            tasks.push(scope.spawn(|| {
                let tree = volume(&archive, &image.shared_cache, &http)?;
                Ok(vec![write(
                    "AppleMediaServices",
                    dyld::DyldCache::extract(&tree)?,
                )?])
            }));
        }
        if missing.contains_key("FairPlayIOKit") {
            tasks.push(scope.spawn(|| {
                let member = member(&archive, &image.kernel_cache)?;
                let collection = im4p::kernel_collection(&member.read(0, member.size as usize)?)?;
                Ok(vec![write("FairPlayIOKit", extract::kernel(&collection)?)?])
            }));
        }
        tasks
            .into_iter()
            .map(|task| {
                task.join()
                    .unwrap_or_else(|_| Err(Error::new("Apple asset extraction panicked")))
            })
            .collect()
    });
    let mut report = InstallReport {
        installed: vec![],
        downloaded: http.downloaded(),
        requests: http.requests(),
    };
    for result in results {
        report.installed.extend(result?);
    }
    report.installed.sort();
    Ok(report)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn member(archive: &RestoreArchive, member: &Member) -> Result<AssetFile> {
    archive.member(&member.name, member.compressed, member.size)
}

/// The APFS tree inside an encrypted disk image of the archive.
fn volume(archive: &RestoreArchive, volume: &Volume, http: &HttpClient) -> Result<ApfsTree> {
    let image = AeaFile::open(member(archive, &volume.member)?, http)?;
    require(
        image.size == volume.filesystem_size,
        &format!("Unexpected filesystem size in {}", volume.member.name),
    )?;
    ApfsTree::open(image.file())
}

fn framework(path: &str, tree: &ApfsTree) -> Result<Vec<u8>> {
    let mut file = apfs::open_file(path, tree)?;
    if !path.ends_with(".icxs") {
        file = apfs::arm64e(file)?;
    }
    require(file.size <= 64 << 20, "Apple framework exceeds size limit")?;
    file.read(0, file.size as usize)
}

/// The restore image over HTTP: small metadata reads share 32 KiB-aligned 64 KiB
/// pages, large reads use exact ranges.
fn remote_file(http: &HttpClient, url: &str, size: u64) -> AssetFile {
    let (http, url) = (http.clone(), url.to_owned());
    let cache = DataCache::new(8 << 20);
    AssetFile::new(size, move |offset, count| {
        if count > 32768 {
            return http.fetch(&url, Some((offset, offset + count as u64)));
        }
        let page = offset & !32767;
        let data = match cache.get(page) {
            Some(data) => data,
            None => {
                let length = (size - page).min(65536);
                let data = Arc::new(http.fetch(&url, Some((page, page + length)))?);
                cache.insert(page, data.clone());
                data
            }
        };
        let inside = (offset - page) as usize;
        require(inside + count <= data.len(), "Truncated asset read")?;
        Ok(data[inside..inside + count].to_vec())
    })
}

/// Writes `data` to `path` through a private temporary file renamed into place.
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| Error::new("Invalid asset path"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let failed =
        |what: &str, error: std::io::Error| Error::new(format!("Cannot {what} {name}: {error}"));
    fs::create_dir_all(directory).map_err(|e| failed("create the folder of", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| failed("secure the folder of", e))?;
    }
    let random = crate::platform_random(8)?;
    let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let temporary = directory.join(format!(".{name}.{suffix}.tmp"));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(failed("write", error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_restore_image_names_its_members() {
        let image = restore_image().unwrap();
        assert!(image.url.starts_with("https://updates.cdn-apple.com/"));
        assert!(image.size > 20 << 30);
        assert!(image.system.member.name.ends_with(".dmg.aea"));
        assert!(image.shared_cache.member.name.ends_with(".dmg.aea"));
        assert_eq!(image.system.member.compressed, image.system.member.size);
        assert!(image.kernel_cache.compressed < image.kernel_cache.size);
        for path in FRAMEWORK_PATHS {
            let name = file_name(path);
            assert!(
                crate::pinned_assets().iter().any(|a| a.name == name),
                "{name}"
            );
        }
    }

    #[test]
    fn writes_privately_and_replaces_an_older_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested").join("asset");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1);
    }
}
