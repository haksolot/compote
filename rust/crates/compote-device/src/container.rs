//! The data container of an app installed with a development signature, reached through
//! house_arrest, and the signed .ipa and debug symbols `compote install --keep-ipa` leaves
//! there for another computer to fetch (TASK-3963).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use idevice::{
    IdeviceError, IdeviceService, RsdService, house_arrest::HouseArrestClient,
    installation_proxy::InstallationProxyClient,
};
use serde::{Deserialize, Serialize};

use crate::{
    Link,
    afc::{Afc, TIMEOUT, attribute, local_name},
};

/// Where the kept files are, in the container. Not Library/Caches or tmp, which iOS empties
/// when it needs space; so a backup of the device includes them.
pub const KEPT: &str = "/Library/compote";
/// Describes the kept files. Written last: without it, there is nothing to fetch.
const MANIFEST: &str = "manifest.json";
/// The app can write to its container too: a larger manifest isn't ours.
const MANIFEST_LIMIT: u64 = 1 << 16;

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    /// Where the app was installed when the files were kept. iOS gives the app another
    /// directory at each install, so another path means that another build may be installed.
    bundle_path: String,
    files: Vec<KeptFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// What `fetch_kept` copied.
#[derive(Debug, PartialEq, Eq)]
pub struct Fetched {
    pub files: Vec<KeptFile>,
    /// The app was installed again since: these may not be the files of the installed build.
    pub outdated: bool,
}

/// Where an installed app is on the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The `.app` directory.
    pub bundle: String,
    /// The data container.
    pub data: String,
}

impl Link {
    pub async fn installed(&mut self, bundle_id: &str) -> Result<Installed> {
        let info = self.app_info(bundle_id).await?;
        let path = |key: &str| {
            info.get(key)
                .and_then(|v| v.as_string())
                .map(|p| p.trim_end_matches('/').to_owned())
                .with_context(|| format!("the device didn't give the {key} of {bundle_id}"))
        };
        Ok(Installed {
            bundle: path("Path")?,
            data: path("Container")?,
        })
    }

    /// What installation_proxy says of the user app `bundle_id`.
    pub(crate) async fn app_info(&mut self, bundle_id: &str) -> Result<plist::Dictionary> {
        let mut proxy = match self {
            Link::Usb(provider) => InstallationProxyClient::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                InstallationProxyClient::connect_rsd(handle, handshake).await?
            }
        };
        let mut apps = proxy
            .get_apps(Some("User"), Some(vec![bundle_id.to_owned()]))
            .await
            .with_context(|| format!("looking for {bundle_id}"))?;
        apps.remove(bundle_id)
            .and_then(|info| info.into_dictionary())
            .with_context(|| format!("{bundle_id} is not installed"))
    }

    pub(crate) async fn container(&mut self, bundle_id: &str) -> Result<Afc> {
        let connect = async {
            let client = match self {
                Link::Usb(provider) => HouseArrestClient::connect(provider).await?,
                Link::Wifi { handle, handshake } => {
                    HouseArrestClient::connect_rsd(handle, handshake).await?
                }
            };
            client.vend_container(bundle_id).await
        };
        let afc = tokio::time::timeout(TIMEOUT, connect)
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .with_context(|| {
                format!(
                    "can't reach the data of {bundle_id} (iOS gives access to it only for an app installed with a development signature, never one from the App Store)"
                )
            })?;
        Ok(Afc(afc))
    }

    /// Leaves copies of `files` in the container of the installed app `bundle_id`, in place
    /// of those kept before. After a failure, nothing is kept.
    pub async fn keep(&mut self, bundle_id: &str, files: &[PathBuf]) -> Result<Vec<KeptFile>> {
        let installed = self.installed(bundle_id).await?;
        let mut afc = self.container(bundle_id).await?;
        keep(&mut afc, installed.bundle, files).await
    }

    /// Removes the files kept for `bundle_id` from the device. Returns whether there were any.
    pub async fn remove_kept(&mut self, bundle_id: &str) -> Result<bool> {
        let mut afc = self.container(bundle_id).await?;
        remove(&mut afc).await
    }

    /// Copies the files kept for `bundle_id` to the directory `out`, checking their hashes.
    /// Replaces no file.
    pub async fn fetch_kept(&mut self, bundle_id: &str, out: &Path) -> Result<Fetched> {
        let installed = self.installed(bundle_id).await?;
        let mut afc = self.container(bundle_id).await?;
        fetch(&mut afc, &installed.bundle, out).await
    }
}

async fn keep(afc: &mut Afc, bundle_path: String, files: &[PathBuf]) -> Result<Vec<KeptFile>> {
    let kept = async {
        afc.remove_dir(KEPT).await?;
        afc.make_dir(KEPT).await?;
        let mut kept: Vec<KeptFile> = Vec::new();
        for path in files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .with_context(|| format!("{} has no file name", path.display()))?;
            if name == MANIFEST || local_name(name) != name || kept.iter().any(|k| k.name == name) {
                bail!("a file named {name:?} can't be kept");
            }
            let (size, sha256) = afc.upload(path, &format!("{KEPT}/{name}")).await?;
            kept.push(KeptFile {
                name: name.to_owned(),
                size,
                sha256,
            });
        }
        let manifest = Manifest {
            bundle_path,
            files: kept,
        };
        afc.write(
            serde_json::to_vec_pretty(&manifest)?.as_slice(),
            &format!("{KEPT}/{MANIFEST}"),
        )
        .await?;
        anyhow::Ok(manifest.files)
    }
    .await;
    if kept.is_err() {
        let _ = afc.remove_dir(KEPT).await;
    }
    kept
}

async fn remove(afc: &mut Afc) -> Result<bool> {
    let kept = afc.attributes(KEPT).await?.is_some();
    afc.remove_dir(KEPT).await?;
    Ok(kept)
}

/// The names of the kept files; none when what is there can't be read, which `fetch` says.
pub(crate) async fn kept_names(afc: &mut Afc) -> Vec<String> {
    let manifest = manifest(afc).await.ok().flatten();
    let files = manifest.into_iter().flat_map(|m| m.files);
    files.map(|f| f.name).collect()
}

/// None when nothing was kept.
async fn manifest(afc: &mut Afc) -> Result<Option<Manifest>> {
    let path = format!("{KEPT}/{MANIFEST}");
    let Some(details) = afc.attributes(&path).await? else {
        return Ok(None);
    };
    let size = attribute(&details, "st_size")
        .and_then(|s| s.parse().ok())
        .filter(|size| *size <= MANIFEST_LIMIT)
        .with_context(|| format!("{path} is not one compote wrote"))?;
    let mut manifest = Vec::new();
    afc.read(&path, size, |data| {
        manifest.extend_from_slice(data);
        Ok(())
    })
    .await?;
    let manifest = serde_json::from_slice(&manifest)
        .with_context(|| format!("{path} is not one compote wrote"))?;
    Ok(Some(manifest))
}

async fn fetch(afc: &mut Afc, bundle_path: &str, out: &Path) -> Result<Fetched> {
    let manifest = manifest(afc).await?.context(
        "nothing was kept for this app: it has to be installed with compote install --keep-ipa",
    )?;

    for file in &manifest.files {
        // The manifest comes from the device: a name must not lead out of `out`.
        if local_name(&file.name) != file.name {
            bail!("{:?} is not a file name", file.name);
        }
        let local = out.join(&file.name);
        if local.symlink_metadata().is_ok() {
            bail!("{} already exists", local.display());
        }
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    for file in &manifest.files {
        let remote = format!("{KEPT}/{}", file.name);
        let local = out.join(&file.name);
        afc.copy(&remote, file.size, None, Some(&file.sha256), &local)
            .await
            .with_context(|| format!("copying {}", file.name))?;
    }
    Ok(Fetched {
        outdated: manifest.bundle_path != bundle_path,
        files: manifest.files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::afc::{CHUNK, fake};

    const BUNDLE: &str = "/private/var/containers/Bundle/Application/A/Hello.app";

    /// An .ipa of several chunks and its symbols, in a directory of this computer.
    fn local() -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let ipa: Vec<u8> = (0..CHUNK * 2 + 5).map(|i| (i % 251) as u8).collect();
        let files = ["Hello.ipa", "Hello.dSYM.zip"].map(|n| dir.path().join(n));
        std::fs::write(&files[0], ipa).unwrap();
        std::fs::write(&files[1], b"symbols").unwrap();
        (dir, files.into())
    }

    fn count(directory: &Path) -> usize {
        std::fs::read_dir(directory).unwrap().count()
    }

    #[tokio::test]
    async fn what_is_kept_is_fetched_byte_for_byte() {
        let (_dir, files) = local();
        let old = "/Library/compote/Old.ipa";
        let tree = fake::tree(&[(old, b"old"), ("/Documents/mine", b"mine")]);
        let mut afc = fake::afc(tree.clone(), usize::MAX);
        let kept = keep(&mut afc, BUNDLE.into(), &files).await.unwrap();
        assert_eq!(kept[1].name, "Hello.dSYM.zip");
        assert_eq!(kept[1].size, 7);
        // Only the files kept before are replaced.
        assert!(!tree.lock().unwrap().contains_key(old));
        assert!(tree.lock().unwrap().contains_key("/Documents/mine"));

        let out = tempfile::tempdir().unwrap();
        let out = out.path().join("new");
        let fetched = fetch(&mut afc, BUNDLE, &out).await.unwrap();
        assert_eq!((&fetched.files, fetched.outdated), (&kept, false));
        for file in &files {
            let copy = out.join(file.file_name().unwrap());
            assert!(std::fs::read(file).unwrap() == std::fs::read(copy).unwrap());
        }
        assert_eq!(count(&out), 2);

        // Nothing is replaced, and an app installed again is noticed.
        let error = fetch(&mut afc, BUNDLE, &out).await.unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
        let other = tempfile::tempdir().unwrap();
        let path = BUNDLE.replace("/A/", "/B/");
        let fetched = fetch(&mut afc, &path, other.path()).await.unwrap();
        assert!(fetched.outdated);

        // Only the kept files are removed.
        assert_eq!(kept_names(&mut afc).await, ["Hello.ipa", "Hello.dSYM.zip"]);
        assert!(remove(&mut afc).await.unwrap());
        assert!(kept_names(&mut afc).await.is_empty());
        assert!(!remove(&mut afc).await.unwrap());
        assert!(tree.lock().unwrap().contains_key("/Documents/mine"));
        assert!(!tree.lock().unwrap().contains_key(KEPT));
    }

    #[tokio::test]
    async fn a_failed_upload_keeps_nothing() {
        let (_dir, files) = local();
        let tree = fake::tree(&[]);
        let mut afc = fake::afc(tree.clone(), CHUNK as usize);
        let error = keep(&mut afc, BUNDLE.into(), &files).await.unwrap_err();
        assert!(format!("{error:#}").contains("Hello.ipa"), "{error:#}");
        assert!(!tree.lock().unwrap().contains_key(KEPT));
        let out = tempfile::tempdir().unwrap();
        let error = fetch(&mut afc, BUNDLE, out.path()).await.unwrap_err();
        assert!(error.to_string().contains("--keep-ipa"), "{error}");
    }

    #[tokio::test]
    async fn a_damaged_file_or_a_name_that_leaves_the_directory_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        let out = parent.path().join("out");
        let manifest = |name: &str| {
            let sha256 = "0".repeat(64);
            serde_json::to_vec(&serde_json::json!({
                "bundle_path": BUNDLE,
                "files": [{ "name": name, "size": 1, "sha256": sha256 }],
            }))
            .unwrap()
        };
        for (name, why) in [("a.ipa", "SHA-256"), ("../a.ipa", "not a file name")] {
            let tree = fake::tree(&[
                ("/Library/compote/manifest.json", &manifest(name)),
                ("/Library/compote/a.ipa", b"x"),
            ]);
            let mut afc = fake::afc(tree, usize::MAX);
            let error = fetch(&mut afc, BUNDLE, &out).await.unwrap_err();
            assert!(format!("{error:#}").contains(why), "{error:#}");
        }
        assert_eq!(count(&out), 0);
        assert_eq!(count(parent.path()), 1);
    }
}
