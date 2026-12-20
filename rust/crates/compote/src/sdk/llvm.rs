//! The linker on Windows: `ld64.lld` and `llvm-lib` from a pinned official LLVM release.
//!
//! The `ld64.lld` the Swift toolchain for Windows ships refuses every Apple object ("This
//! version of lld does not support linking for platform iOS"), and LLD before 23 does not
//! read Xcode 27's `.tbd` files (`arm64e.x1` targets). LLVM 23.1.7's release links iOS apps
//! against the untouched SDK (TASK-5e21).
//!
//! Each file is pinned by its own SHA-256 (ADR-3c99), so the download stops as soon as both
//! are read: about 60% of the 275 MB archive. Decoding needs the archive's 1 GiB zstd window.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub const VERSION: &str = "23.1.7";
const ARCHIVE: &str = "clang+llvm-23.1.7-x86_64-pc-windows-msvc.tar.zst";
const ARCHIVE_SIZE: u64 = 275_136_225;
/// The archive's frame declares a 1 GiB window (`2^30`).
const WINDOW_LOG_MAX: u32 = 30;

/// The files taken from the archive's `bin/`, with their SHA-256.
pub const FILES: [(&str, &str); 2] = [
    (
        "ld64.lld.exe",
        "2e75d9e8845917c36f73233d0fc6b3f7fca6d6e0423ed452dc54ede81feb9a6c",
    ),
    (
        "llvm-lib.exe",
        "0e3e2d741e80510b8eb71d3bcd58f230e19cc35fe82cc7116ebdceb250471b62",
    ),
];

pub fn url() -> String {
    format!("https://github.com/llvm/llvm-project/releases/download/llvmorg-{VERSION}/{ARCHIVE}")
}

/// `<cache>/llvm-<version>`, kept across SDK installs.
pub fn directory() -> Result<PathBuf> {
    let cache = compote_anisette::compote_cache_directory()
        .context("Could not find compote's cache directory")?;
    Ok(cache.join(format!("llvm-{VERSION}")))
}

/// The directory with the pinned files, downloaded first if any is missing or altered.
pub fn ensure() -> Result<PathBuf> {
    let dir = directory()?;
    if FILES
        .iter()
        .all(|(name, hash)| matches(&dir.join(name), hash))
    {
        return Ok(dir);
    }
    println!(
        "[Downloading] the linker from LLVM {VERSION} (at most {} MB)",
        ARCHIVE_SIZE / 1_000_000
    );
    let response = ureq::get(&url())
        .call()
        .with_context(|| format!("Could not download {}", url()))?;
    extract(response.into_body().into_reader(), &dir, &FILES)
        .with_context(|| format!("Could not read {}", url()))?;
    Ok(dir)
}

fn matches(path: &Path, hash: &str) -> bool {
    std::fs::read(path).is_ok_and(|data| hex(&Sha256::digest(&data)) == hash)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes each of `files` found as `<top>/bin/<name>` in the `.tar.zst` stream into `dir`,
/// checking its SHA-256 before it takes its name, and stops reading once all are written.
pub fn extract(reader: impl Read, dir: &Path, files: &[(&str, &str)]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
    let mut decoder = zstd::stream::read::Decoder::new(reader)?;
    decoder.window_log_max(WINDOW_LOG_MAX)?;
    let mut archive = tar::Archive::new(decoder);
    let mut missing = files.to_vec();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let Some(index) = missing.iter().position(|(name, _)| in_bin(&path, name)) else {
            continue;
        };
        let (name, hash) = missing.remove(index);
        let part = dir.join(format!("{name}.part"));
        let written = (|| -> Result<String> {
            let mut file = std::fs::File::create(&part)?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0; 1 << 20];
            loop {
                let read = entry.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
                file.write_all(&buffer[..read])?;
            }
            Ok(hex(&hasher.finalize()))
        })();
        let actual = match written {
            Ok(actual) => actual,
            Err(error) => {
                let _ = std::fs::remove_file(&part);
                return Err(error.context(format!("Could not write {}", part.display())));
            }
        };
        if actual != hash {
            let _ = std::fs::remove_file(&part);
            bail!("{name} has SHA-256 {actual}, expected {hash}");
        }
        std::fs::rename(&part, dir.join(name))?;
        if missing.is_empty() {
            return Ok(());
        }
    }
    let names: Vec<&str> = missing.iter().map(|(name, _)| *name).collect();
    bail!("The archive has no bin/{}", names.join(", bin/"))
}

/// `path` is `<top>/bin/<name>`.
fn in_bin(path: &Path, name: &str) -> bool {
    let parts: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    parts.len() == 3 && parts[1] == "bin" && parts[2] == name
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
        zstd::encode_all(&builder.into_inner().unwrap()[..], 3).unwrap()
    }

    fn sha(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn extracts_the_pinned_files_and_stops() {
        let lld: &[u8] = b"lld";
        let lib: &[u8] = b"lib";
        let mut data = archive(&[
            ("llvm/bin/clang.exe", b"clang"),
            ("llvm/bin/ld64.lld.exe", lld),
            ("llvm/lib/llvm-lib.exe", b"not this one"),
            ("llvm/bin/llvm-lib.exe", lib),
        ]);
        // Garbage after the members: never read, since reading stops at the last file.
        data.extend_from_slice(&[0xff; 64]);
        let dir = tempfile::tempdir().unwrap();
        let (lld_hash, lib_hash) = (sha(lld), sha(lib));
        let files = [
            ("ld64.lld.exe", lld_hash.as_str()),
            ("llvm-lib.exe", lib_hash.as_str()),
        ];
        extract(&data[..], dir.path(), &files).unwrap();
        assert_eq!(std::fs::read(dir.path().join("ld64.lld.exe")).unwrap(), lld);
        assert_eq!(std::fs::read(dir.path().join("llvm-lib.exe")).unwrap(), lib);
        assert!(!dir.path().join("clang.exe").exists());
    }

    #[test]
    fn rejects_an_altered_file() {
        let data = archive(&[("llvm/bin/ld64.lld.exe", b"tampered")]);
        let dir = tempfile::tempdir().unwrap();
        let expected = sha(b"lld");
        let error = extract(&data[..], dir.path(), &[("ld64.lld.exe", &expected)]).unwrap_err();
        assert!(error.to_string().contains("expected"), "{error:#}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn names_a_missing_file() {
        let data = archive(&[("llvm/bin/clang.exe", b"clang")]);
        let dir = tempfile::tempdir().unwrap();
        let error = extract(&data[..], dir.path(), &[("ld64.lld.exe", "00")]).unwrap_err();
        assert!(error.to_string().contains("bin/ld64.lld.exe"), "{error:#}");
    }

    #[test]
    fn url_is_pinned() {
        assert_eq!(
            url(),
            "https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.7/\
             clang+llvm-23.1.7-x86_64-pc-windows-msvc.tar.zst"
        );
    }

    /// Downloads from GitHub: `cargo test -p compote llvm -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_the_pinned_linker() {
        let dir = tempfile::tempdir().unwrap();
        let response = ureq::get(&url()).call().unwrap();
        extract(response.into_body().into_reader(), dir.path(), &FILES).unwrap();
        for (name, hash) in FILES {
            assert!(matches(&dir.path().join(name), hash), "{name}");
        }
    }
}
