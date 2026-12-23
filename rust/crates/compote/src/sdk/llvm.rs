//! The linker: `ld64.lld` built by compote's own CI from LLVM's pinned source release.
//!
//! The `ld64.lld` the Swift toolchain for Windows ships refuses every Apple object ("This
//! version of lld does not support linking for platform iOS"), and LLD before 23 does not
//! read Xcode 27's `.tbd` files (`arm64e.x1` targets). `scripts/build-lld.sh` builds LLD
//! 23.1.7 and the `Linker` workflow publishes it as the release `lld-<version>` (TASK-5e21,
//! ADR-4d50); each archive is pinned here by its SHA-256 (ADR-3c99).

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub const VERSION: &str = "23.1.7";
const RELEASE: &str = "https://github.com/haksolot/compote/releases/download/lld-23.1.7";
/// The archives are 24 to 33 MB.
const MAX_ARCHIVE: u64 = 64 << 20;

/// An archive of the release for one host.
pub struct Archive {
    pub host: &'static str,
    pub sha256: &'static str,
    /// The files taken from it, beside each other in its top directory.
    pub files: &'static [&'static str],
}

pub const ARCHIVES: [Archive; 3] = [
    Archive {
        host: "windows-x86_64",
        sha256: "76f5bd3d217f3784ea59adc0f49c3cb361e8f0d1818d881ec1fc904f871aecd6",
        files: &["ld64.lld.exe", "llvm-lib.exe"],
    },
    Archive {
        host: "linux-x86_64",
        sha256: "6046e115f4a6d59b4e136cbfda2c63811046d909776004357d2fe7f6feea0c3f",
        files: &["ld64.lld"],
    },
    Archive {
        host: "linux-aarch64",
        sha256: "dfdd73b3502f090e1a6d10d051ff358d90811ce39e091f1c14424b080a263af1",
        files: &["ld64.lld"],
    },
];

impl Archive {
    pub fn name(&self) -> String {
        format!("ld64.lld-{VERSION}-{}.tar.gz", self.host)
    }

    pub fn url(&self) -> String {
        format!("{RELEASE}/{}", self.name())
    }
}

/// The archive built for this machine, if the release has one.
#[cfg(test)]
fn for_host() -> Option<&'static Archive> {
    for_arch(std::env::consts::ARCH)
}

/// The archive built for this system on `arch`, if the release has one.
pub fn for_arch(arch: &str) -> Option<&'static Archive> {
    let host = host(arch);
    ARCHIVES.iter().find(|archive| archive.host == host)
}

/// This system on `arch`, as the releases name it.
pub(super) fn host(arch: &str) -> String {
    format!("{}-{arch}", std::env::consts::OS)
}

/// `name` in the cache for this machine's files, and beside it for another's.
pub(super) fn cache_name(name: String, archive_host: &str) -> String {
    if archive_host == host(std::env::consts::ARCH) {
        name
    } else {
        format!("{name}-{archive_host}")
    }
}

/// `<cache>/lld-<version>`, kept across SDK installs.
fn directory(archive: &Archive) -> Result<PathBuf> {
    let cache = compote_anisette::compote_cache_directory()
        .context("Could not find compote's cache directory")?;
    Ok(cache.join(cache_name(format!("lld-{VERSION}"), archive.host)))
}

/// The directory with that host's linker, downloaded and checked first if it is not there.
pub fn ensure(archive: &Archive) -> Result<PathBuf> {
    let dir = directory(archive)?;
    let stamp = dir.join(".sha256");
    let complete = archive.files.iter().all(|file| dir.join(file).is_file());
    if complete && std::fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == archive.sha256) {
        return Ok(dir);
    }
    let data = download(&archive.url(), MAX_ARCHIVE)?;
    install(&data, archive, &dir)?;
    Ok(dir)
}

/// Checks `data` against the archive's SHA-256, then writes its files into `dir`.
pub fn install(data: &[u8], archive: &Archive, dir: &Path) -> Result<()> {
    unpack_checked(data, &archive.name(), archive.sha256, archive.files, dir)
}

/// Checks the `.tar.gz` `data` (called `name`) against `sha256`, then replaces `dir` with the
/// `files` of its top directory and a `.sha256` stamp.
pub(super) fn unpack_checked(
    data: &[u8],
    name: &str,
    sha256: &str,
    files: &[&str],
    dir: &Path,
) -> Result<()> {
    let actual = hex(&Sha256::digest(data));
    if actual != sha256 {
        bail!("{name} has SHA-256 {actual}, expected {sha256}");
    }
    if dir.symlink_metadata().is_ok() {
        std::fs::remove_dir_all(dir)
            .with_context(|| format!("Could not remove {}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
    let mut missing: Vec<&str> = files.to_vec();
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(data));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let Some(index) = missing.iter().position(|file| in_top(&path, file)) else {
            continue;
        };
        let file = missing.remove(index);
        let target = dir.join(file);
        entry
            .unpack(&target)
            .with_context(|| format!("Could not write {}", target.display()))?;
    }
    if !missing.is_empty() {
        bail!("{name} has no {}", missing.join(", "));
    }
    std::fs::write(dir.join(".sha256"), sha256)?;
    Ok(())
}

/// Downloads `url`, at most `max` bytes.
pub(super) fn download(url: &str, max: u64) -> Result<Vec<u8>> {
    println!("[Downloading] {url}");
    let mut data = Vec::new();
    ureq::get(url)
        .call()
        .with_context(|| format!("Could not download {url}"))?
        .into_body()
        .into_reader()
        .take(max)
        .read_to_end(&mut data)
        .with_context(|| format!("Could not download {url}"))?;
    Ok(data)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `path` is `<top>/<file>`.
fn in_top(path: &Path, file: &str) -> bool {
    let parts: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    parts.len() == 2 && parts[1] == file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, data) in members {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, path, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    fn pinned(data: &[u8]) -> Archive {
        Archive {
            host: "test",
            sha256: hex(&Sha256::digest(data)).leak(),
            files: &["ld64.lld", "llvm-lib"],
        }
    }

    #[test]
    fn installs_the_pinned_files() {
        let data = archive(&[
            ("lld/LICENSE.TXT", b"licence"),
            ("lld/ld64.lld", b"lld"),
            ("lld/sub/llvm-lib", b"not this one"),
            ("lld/llvm-lib", b"lib"),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("lld");
        install(&data, &pinned(&data), &target).unwrap();
        assert_eq!(std::fs::read(target.join("ld64.lld")).unwrap(), b"lld");
        assert_eq!(std::fs::read(target.join("llvm-lib")).unwrap(), b"lib");
        assert!(!target.join("LICENSE.TXT").exists());
    }

    #[test]
    fn rejects_an_altered_archive() {
        let data = archive(&[("lld/ld64.lld", b"lld"), ("lld/llvm-lib", b"lib")]);
        let mut altered = data.clone();
        let last = altered.len() - 1;
        altered[last] ^= 1;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("lld");
        let error = install(&altered, &pinned(&data), &target).unwrap_err();
        assert!(error.to_string().contains("expected"), "{error:#}");
        assert!(!target.exists());
    }

    #[test]
    fn names_a_missing_file() {
        let data = archive(&[("lld/ld64.lld", b"lld")]);
        let dir = tempfile::tempdir().unwrap();
        let error = install(&data, &pinned(&data), &dir.path().join("lld")).unwrap_err();
        assert!(error.to_string().contains("llvm-lib"), "{error:#}");
    }

    #[test]
    fn urls_are_pinned() {
        assert_eq!(
            ARCHIVES[0].url(),
            "https://github.com/haksolot/compote/releases/download/lld-23.1.7/\
             ld64.lld-23.1.7-windows-x86_64.tar.gz"
        );
        assert!(ARCHIVES.iter().all(|a| a.url().contains(a.host)));
    }

    /// Downloads this host's archive: `cargo test -p compote llvm -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_the_pinned_linker() {
        let Some(archive) = for_host() else { return };
        let mut data = Vec::new();
        ureq::get(&archive.url())
            .call()
            .unwrap()
            .into_body()
            .into_reader()
            .read_to_end(&mut data)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        install(&data, archive, &dir.path().join("lld")).unwrap();
        for file in archive.files {
            assert!(dir.path().join("lld").join(file).is_file(), "{file}");
        }
    }
}
