//! The Swift toolchain compote builds with: swift.org's release, pinned by SHA-256 (ADR-3c99),
//! downloaded by `compote setup` into compote's cache and run by compote with the environment
//! it needs, so that nothing has to be installed beside compote (ADR-4d50).
//!
//! Which Swift compote runs, first match wins: `COMPOTE_SWIFT`, compote's own toolchain, then
//! `swift` on the `PATH`.

mod cab;
mod linux;
mod msi;
pub mod msvc;
mod windows;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub const VERSION: &str = "6.4.4";

/// A Swift toolchain to run: its `swift` and the environment it needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Swift {
    pub exe: PathBuf,
    /// Directories put before the `PATH` (Windows: the toolchain's DLLs and the runtime's).
    pub path: Vec<PathBuf>,
    pub env: Vec<(String, OsString)>,
    /// Which of the three it is, for `compote doctor`.
    pub source: Source,
    /// `swiftc` flags for what SwiftPM compiles for this computer (manifests, macros,
    /// plugins), given through `-Xbuild-tools-swiftc`: never for the iOS targets.
    pub host_flags: Vec<OsString>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `COMPOTE_SWIFT`.
    Variable,
    /// compote's own, installed by `compote setup`.
    Compote,
    /// `swift` on the `PATH`.
    Path,
}

impl Swift {
    /// `swift` with its environment.
    pub fn command(&self) -> Command {
        self.run(&self.exe)
    }

    /// A tool beside `swift` (`swiftc`, `clang`, `llvm-ar`), with the same environment.
    pub fn tool(&self, name: &str) -> Command {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        self.run(&self.exe.with_file_name(name))
    }

    /// Where a tool beside `swift` is.
    pub fn tool_path(&self, name: &str) -> Result<PathBuf> {
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        if self.exe.is_absolute() {
            return Ok(self.exe.with_file_name(exe(name)));
        }
        // `swift` on the PATH: the first directory that has both.
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .find(|d| d.join(exe("swift")).is_file() && d.join(exe(name)).is_file())
            .map(|d| d.join(exe(name)))
            .with_context(|| format!("Could not find {name} beside swift"))
    }

    fn run(&self, exe: &Path) -> Command {
        let mut command = Command::new(exe);
        if !self.path.is_empty() {
            let current = std::env::var_os("PATH").unwrap_or_default();
            let paths = self
                .path
                .iter()
                .cloned()
                .chain(std::env::split_paths(&current));
            if let Ok(joined) = std::env::join_paths(paths) {
                command.env("PATH", joined);
            }
        }
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
    }

    /// `swift <tool>` (`build`, `package`) with the flags for host compilations.
    pub fn swiftpm(&self, tool: &str) -> Command {
        let mut command = self.command();
        command.arg(tool);
        for flag in &self.host_flags {
            command.arg("-Xbuild-tools-swiftc").arg(flag);
        }
        command
    }
}

/// The toolchain compote runs: `COMPOTE_SWIFT`, compote's own, or `swift` on the `PATH`.
pub fn resolve() -> Swift {
    if let Some(exe) = std::env::var_os("COMPOTE_SWIFT") {
        return Swift {
            exe: exe.into(),
            path: Vec::new(),
            env: Vec::new(),
            source: Source::Variable,
            host_flags: Vec::new(),
        };
    }
    if let Some(swift) = installed() {
        return swift;
    }
    Swift {
        exe: PathBuf::from("swift"),
        path: Vec::new(),
        env: Vec::new(),
        source: Source::Path,
        host_flags: Vec::new(),
    }
}

/// `<cache>/swift-<version>`.
pub fn directory() -> Result<PathBuf> {
    let cache = compote_anisette::compote_cache_directory()
        .context("Could not find compote's cache directory")?;
    Ok(cache.join(format!("swift-{VERSION}")))
}

/// compote's own toolchain, when `compote setup` installed it completely.
pub fn installed() -> Option<Swift> {
    let dir = directory().ok()?;
    let stamp = std::fs::read_to_string(dir.join(STAMP)).ok()?;
    let pin = pin_for_host().ok()?;
    if stamp.trim() != pin.stamp() {
        return None;
    }
    let swift = pin.swift(&dir);
    swift.exe.is_file().then_some(swift)
}

/// Written last into the toolchain's directory: the pin it was installed from.
const STAMP: &str = ".compote-toolchain";

/// What compote downloads for this host.
pub enum Pin {
    Linux(&'static linux::Archive),
    Windows,
}

impl Pin {
    fn stamp(&self) -> String {
        match self {
            Pin::Linux(archive) => archive.sha256.to_owned(),
            Pin::Windows => windows::stamp(),
        }
    }

    fn swift(&self, dir: &Path) -> Swift {
        match self {
            Pin::Linux(_) => Swift {
                exe: dir.join("usr/bin/swift"),
                path: Vec::new(),
                env: Vec::new(),
                source: Source::Compote,
                host_flags: Vec::new(),
            },
            Pin::Windows => windows::swift(dir),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Pin::Linux(archive) => archive.name(),
            Pin::Windows => windows::describe(),
        }
    }
}

/// The pin for this machine, or why there is none.
pub fn pin_for_host() -> Result<Pin> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok(Pin::Windows),
        ("linux", arch) => {
            let os_release = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default();
            linux::archive_for(&os_release, arch).map(Pin::Linux)
        }
        (os, arch) => bail!(
            "compote does not download Swift for {os} {arch}: install Swift {VERSION} from \
             https://swift.org/install or set COMPOTE_SWIFT"
        ),
    }
}

/// compote's own toolchain, downloaded, checked and installed first if it is not there.
pub fn ensure() -> Result<Swift> {
    if let Some(swift) = installed() {
        return Ok(swift);
    }
    let pin = pin_for_host()?;
    let dir = directory()?;
    println!(
        "Installing Swift {VERSION} ({}) into {}",
        pin.describe(),
        dir.display()
    );
    // A fresh directory beside the final one, renamed into place when complete.
    let staging = dir.with_extension("partial");
    remove(&staging)?;
    std::fs::create_dir_all(&staging)
        .with_context(|| format!("Could not create {}", staging.display()))?;
    let result = match &pin {
        Pin::Linux(archive) => linux::install(archive, &staging),
        Pin::Windows => windows::install(&staging),
    };
    if let Err(error) = result {
        let _ = remove(&staging);
        return Err(error);
    }
    std::fs::write(staging.join(STAMP), pin.stamp())?;
    remove(&dir)?;
    std::fs::rename(&staging, &dir)
        .with_context(|| format!("Could not move {} to {}", staging.display(), dir.display()))?;
    let swift = pin.swift(&dir);
    if !swift.exe.is_file() {
        bail!("The installed toolchain has no {}", swift.exe.display());
    }
    println!("Swift {VERSION} is installed.");
    Ok(swift)
}

fn remove(path: &Path) -> Result<()> {
    if path.symlink_metadata().is_ok() {
        std::fs::remove_dir_all(path)
            .with_context(|| format!("Could not remove {}", path.display()))?;
    }
    Ok(())
}

/// Downloads `url` (or the `range` of its bytes) into `path`, checking it against `sha256`
/// as it comes. `size` is the expected length. The file is removed when it does not match.
fn download_checked(
    url: &str,
    range: Option<(u64, u64)>,
    size: u64,
    sha256: &str,
    path: &Path,
) -> Result<()> {
    println!("[Downloading] {url} ({} MB)", size >> 20);
    let mut request = ureq::get(url);
    if let Some((offset, length)) = range {
        request = request.header("Range", format!("bytes={offset}-{}", offset + length - 1));
    }
    let response = request
        .call()
        .with_context(|| format!("Could not download {url}"))?;
    if range.is_some() && response.status() != 206 {
        bail!(
            "{url} did not answer the byte range (HTTP {})",
            response.status()
        );
    }
    let mut reader = response.into_body().into_reader().take(size + 1);
    let file = std::fs::File::create(path)
        .with_context(|| format!("Could not write {}", path.display()))?;
    let mut writer = std::io::BufWriter::with_capacity(1 << 20, file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    let mut shown = 0u64;
    loop {
        let n = reader
            .read(&mut buffer)
            .with_context(|| format!("Could not download {url}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        writer.write_all(&buffer[..n])?;
        total += n as u64;
        if total - shown >= 100 << 20 {
            shown = total;
            println!("  {} / {} MB", total >> 20, size >> 20);
        }
    }
    writer.flush()?;
    drop(writer);
    let actual = crate::sdk::llvm::hex(&hasher.finalize());
    if total != size || actual != sha256 {
        let _ = std::fs::remove_file(path);
        bail!(
            "{url} gave {total} bytes with SHA-256 {actual}, expected {size} bytes with {sha256}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_swift_with_its_directories_first_on_the_path_and_its_variables() {
        let swift = Swift {
            exe: PathBuf::from("swift"),
            path: vec![PathBuf::from("toolchain-bin"), PathBuf::from("runtime-bin")],
            env: vec![("SDKROOT".to_owned(), OsString::from("sdk"))],
            source: Source::Compote,
            host_flags: Vec::new(),
        };
        let command = swift.command();
        let env: Vec<_> = command.get_envs().collect();
        let path = env
            .iter()
            .find(|(k, _)| k.to_str() == Some("PATH"))
            .and_then(|(_, v)| *v)
            .unwrap();
        let paths: Vec<_> = std::env::split_paths(path).collect();
        assert_eq!(
            paths[..2],
            [PathBuf::from("toolchain-bin"), PathBuf::from("runtime-bin")]
        );
        assert!(
            env.iter()
                .any(|(k, v)| k.to_str() == Some("SDKROOT") && *v == Some("sdk".as_ref()))
        );
    }

    #[test]
    fn a_swift_from_the_path_or_the_variable_changes_no_environment() {
        let swift = Swift {
            exe: PathBuf::from("swift"),
            path: Vec::new(),
            env: Vec::new(),
            source: Source::Path,
            host_flags: Vec::new(),
        };
        assert_eq!(swift.command().get_envs().count(), 0);
    }

    #[test]
    fn every_supported_host_has_a_pin() {
        if matches!(
            (std::env::consts::OS, std::env::consts::ARCH),
            ("windows", "x86_64")
        ) {
            assert!(matches!(pin_for_host(), Ok(Pin::Windows)));
        }
        if std::env::consts::OS == "macos" {
            let error = pin_for_host().err().unwrap();
            assert!(error.to_string().contains("COMPOTE_SWIFT"), "{error:#}");
        }
    }
}
