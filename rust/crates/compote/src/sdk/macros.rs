//! Apple's macros: OpenAppleMacrosServer built by compote's CI from a pinned OpenAppleMacros tag.
//!
//! The iOS SDK's macros (`@State`, `#Preview`, `@Entry`...) are implemented in Apple's
//! proprietary plugins, which only run on macOS. xtool-org/OpenAppleMacros reimplements them
//! in one executable that speaks the compiler plugin protocol; xtool publishes it for Linux
//! only and without checksums. `scripts/build-oam.sh` builds it and the `Macros` workflow
//! publishes it as the release `oam-<version>` for Windows x86_64 and Linux x86_64 and aarch64
//! (TASK-05ea, ADR-4d50); each archive is pinned here by its SHA-256 (ADR-3c99).
//!
//! swiftc runs the server for a macro module when `-external-plugin-path <plugins>#<server>`
//! is given and `<plugins>` holds a library file for that module: the files are empty stubs,
//! one per module of the archive's `info.json`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::llvm::{cache_name, download, host, unpack_checked};

pub const VERSION: &str = "1.4.1";
/// The releases `oam-<version>` are under it.
const RELEASES: &str = "https://github.com/haksolot/compote/releases/download";
/// The archives are a few MB.
const MAX_ARCHIVE: u64 = 64 << 20;

/// An archive of the release for one host.
pub struct Archive {
    pub host: &'static str,
    /// `None` until the release exists: an unpinned archive is never downloaded.
    pub sha256: Option<&'static str>,
}

/// The SHA-256s of the release oam-1.4.1's SHA256SUMS (Macros workflow run 50824705488).
pub const ARCHIVES: [Archive; 3] = [
    Archive {
        host: "windows-x86_64",
        sha256: Some("38a7a2b0240570ac2686eb2b675281ea61d36422a103f411b6370a52e8648c4e"),
    },
    Archive {
        host: "linux-x86_64",
        sha256: Some("dbc43c6e72b75e0876716362240f267cc0966aabdcaba802b325fbbacb856a6a"),
    },
    Archive {
        host: "linux-aarch64",
        sha256: Some("17c5688e85fe0b68620692ebe254f495f6be1267a72ab0a2d99ecc92ae6312a2"),
    },
];

impl Archive {
    pub fn name(&self) -> String {
        format!("OpenAppleMacrosServer-{VERSION}-{}.tar.gz", self.host)
    }

    pub fn url(&self) -> String {
        format!("{RELEASES}/oam-{VERSION}/{}", self.name())
    }

    /// The files taken from the archive.
    fn files(&self) -> Vec<&'static str> {
        let windows = self.host.starts_with("windows");
        let mut files = vec![server_name(windows), "info.json"];
        if windows {
            files.extend(RUNTIME);
        }
        files
    }
}

/// The Visual C++ runtime the Windows server loads, shipped beside it in its archive: Windows
/// looks for DLLs in the executable's directory first.
const RUNTIME: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

fn server_name(windows: bool) -> &'static str {
    if windows {
        "OpenAppleMacrosServer.exe"
    } else {
        "OpenAppleMacrosServer"
    }
}

/// The pinned archive built for this machine, if the release has one.
#[cfg(test)]
fn for_host() -> Option<&'static Archive> {
    for_arch(std::env::consts::ARCH)
}

/// The pinned archive built for this system on `arch`, if the release has one.
pub fn for_arch(arch: &str) -> Option<&'static Archive> {
    let host = host(arch);
    ARCHIVES
        .iter()
        .find(|archive| archive.host == host && archive.sha256.is_some())
}

/// `<cache>/oam-<version>`, kept across SDK installs.
fn directory(archive: &Archive) -> Result<PathBuf> {
    let cache = compote_anisette::compote_cache_directory()
        .context("Could not find compote's cache directory")?;
    Ok(cache.join(cache_name(format!("oam-{VERSION}"), archive.host)))
}

/// The directory with that host's server, downloaded and checked first if it is not there.
pub fn ensure(archive: &Archive) -> Result<PathBuf> {
    let sha256 = archive
        .sha256
        .with_context(|| format!("{} is not pinned", archive.name()))?;
    let dir = directory(archive)?;
    let complete = archive.files().iter().all(|file| dir.join(file).is_file());
    let stamp = std::fs::read_to_string(dir.join(".sha256"));
    if complete && stamp.is_ok_and(|s| s.trim() == sha256) {
        return Ok(dir);
    }
    let data = download(&archive.url(), MAX_ARCHIVE)?;
    unpack_checked(&data, &archive.name(), sha256, &archive.files(), &dir)?;
    Ok(dir)
}

/// The stub swiftc looks for in an external plugin directory for `module`.
pub fn stub_name(module: &str) -> String {
    if cfg!(windows) {
        format!("{module}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{module}.dylib")
    } else {
        format!("lib{module}.so")
    }
}

/// Puts the server of `dir` (an extracted archive) in `<toolset>/bin` and a stub for each
/// module of its `info.json` in `<toolset>/plugins`.
pub fn install(dir: &Path, toolset: &Path) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Info {
        plugins: Vec<String>,
    }
    let info: Info = serde_json::from_slice(
        &std::fs::read(dir.join("info.json"))
            .with_context(|| format!("Could not read {}", dir.join("info.json").display()))?,
    )
    .context("info.json is not {\"plugins\": [...]}")?;
    let server = server_name(cfg!(windows));
    let bin = toolset.join("bin");
    std::fs::create_dir_all(&bin)?;
    let runtime: &[&str] = if cfg!(windows) { &RUNTIME } else { &[] };
    for file in std::iter::once(&server).chain(runtime) {
        std::fs::copy(dir.join(file), bin.join(file))
            .with_context(|| format!("Could not copy {file} into {}", bin.display()))?;
    }
    let plugins = toolset.join("plugins");
    std::fs::create_dir_all(&plugins)?;
    for module in &info.plugins {
        if module.is_empty() || module.contains(['/', '\\', '.']) {
            anyhow::bail!("info.json names an invalid module {module:?}");
        }
        std::fs::write(plugins.join(stub_name(module)), b"")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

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

    #[test]
    fn installs_the_server_and_its_stubs() {
        let server = server_name(cfg!(windows));
        let top = "OpenAppleMacrosServer-1.4.1-test";
        let runtime: &[&str] = if cfg!(windows) { &RUNTIME } else { &[] };
        let mut members = vec![
            (format!("{top}/LICENSE.md"), &b"MIT"[..]),
            (format!("{top}/{server}"), b"server"),
            (
                format!("{top}/info.json"),
                br#"{"plugins":["PreviewsMacros","SwiftUIMacros"]}"#,
            ),
        ];
        for dll in runtime {
            members.push((format!("{top}/{dll}"), b"dll"));
        }
        let members: Vec<(&str, &[u8])> = members.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        let data = archive(&members);
        let sha256 = super::super::llvm::hex(&Sha256::digest(&data));
        let dir = tempfile::tempdir().unwrap();
        let extracted = dir.path().join("oam");
        let mut files = vec![server, "info.json"];
        files.extend(runtime);
        unpack_checked(&data, "oam.tar.gz", &sha256, &files, &extracted).unwrap();

        let toolset = dir.path().join("toolset");
        install(&extracted, &toolset).unwrap();
        assert_eq!(
            std::fs::read(toolset.join("bin").join(server)).unwrap(),
            b"server"
        );
        for dll in runtime {
            assert_eq!(
                std::fs::read(toolset.join("bin").join(dll)).unwrap(),
                b"dll"
            );
        }
        for module in ["PreviewsMacros", "SwiftUIMacros"] {
            let stub = toolset.join("plugins").join(stub_name(module));
            assert_eq!(std::fs::read(&stub).unwrap(), b"", "{}", stub.display());
        }

        let error =
            unpack_checked(&data, "oam.tar.gz", &"0".repeat(64), &files, &extracted).unwrap_err();
        assert!(error.to_string().contains("expected"), "{error:#}");
    }

    #[test]
    fn refuses_a_module_with_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let server = server_name(cfg!(windows));
        std::fs::write(dir.path().join(server), b"server").unwrap();
        std::fs::write(dir.path().join("info.json"), br#"{"plugins":["../x"]}"#).unwrap();
        assert!(install(dir.path(), &dir.path().join("toolset")).is_err());
    }

    #[test]
    fn urls_and_pins() {
        assert_eq!(
            ARCHIVES[0].url(),
            "https://github.com/haksolot/compote/releases/download/oam-1.4.1/\
             OpenAppleMacrosServer-1.4.1-windows-x86_64.tar.gz"
        );
        for archive in &ARCHIVES {
            if let Some(sha256) = archive.sha256 {
                assert!(
                    sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                    "{}",
                    archive.host
                );
            }
        }
    }

    /// Downloads and installs this host's server: `cargo test -p compote macros -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_the_pinned_server() {
        let Some(archive) = for_host() else { return };
        let data = download(&archive.url(), MAX_ARCHIVE).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let extracted = dir.path().join("oam");
        unpack_checked(
            &data,
            &archive.name(),
            archive.sha256.unwrap(),
            &archive.files(),
            &extracted,
        )
        .unwrap();
        let toolset = dir.path().join("toolset");
        install(&extracted, &toolset).unwrap();
        let server = toolset.join("bin").join(server_name(cfg!(windows)));
        let status = std::process::Command::new(&server)
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{} {status}", server.display());
        assert!(
            toolset
                .join("plugins")
                .join(stub_name("SwiftUIMacros"))
                .is_file()
        );
    }
}
