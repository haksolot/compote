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
/// What it takes once installed: 3.7 GB on Windows, and 3.67 to 3.77 for the Linux archives.
const DISK: u64 = 3_700_000_000;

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
    /// What installing it downloads, in bytes.
    pub fn download_size(&self) -> u64 {
        match self {
            Pin::Linux(archive) => archive.size,
            Pin::Windows => windows::CONTAINERS.iter().map(|c| c.size).sum(),
        }
    }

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

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// What `ensure` is about to do, said before it starts. `other`: the version of the Swift
/// on the `PATH`.
fn announcement(pin: &Pin, dir: &Path, other: Option<&str>) -> String {
    let download = pin.download_size();
    let why = other.map_or_else(String::new, |other| {
        format!(
            "The Swift {other} on your PATH stays as it is. compote builds with its own, whose \
             version and files it has checked; to use yours instead, stop here and set \
             COMPOTE_SWIFT to its path.\n"
        )
    });
    format!(
        "Installing Swift {VERSION} for compote alone: {} to download, then {} of disk ({} while \
         it unpacks).\n{why}  from {}\n  into {}",
        gigabytes(download),
        gigabytes(DISK),
        gigabytes(DISK + download),
        pin.describe(),
        dir.display()
    )
}

/// compote's own toolchain, downloaded, checked and installed first if it is not there.
/// `other`: the version of the Swift on the `PATH`, if any.
pub fn ensure(other: Option<&str>) -> Result<Swift> {
    if let Some(swift) = installed() {
        return Ok(swift);
    }
    let pin = pin_for_host()?;
    let dir = directory()?;
    println!("{}", announcement(&pin, &dir, other));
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

fn downloading(url: &str, part: Option<(usize, usize)>, size: u64) -> String {
    let part = part.map_or_else(String::new, |(n, of)| format!("part {n} of {of}, "));
    format!("[Downloading] {url} ({part}{} MB)", size >> 20)
}

/// Downloads `url` (or the `range` of its bytes) into `path`, checking it against `sha256`
/// as it comes. `size` is the expected length. The file is removed when it does not match.
/// `part`: which of the parts of this file it is, for the person who waits.
fn download_checked(
    url: &str,
    part: Option<(usize, usize)>,
    range: Option<(u64, u64)>,
    size: u64,
    sha256: &str,
    path: &Path,
) -> Result<()> {
    println!("{}", downloading(url, part, size));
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
    fn says_what_it_takes_before_it_starts() {
        let dir = Path::new("cache");
        let windows = announcement(&Pin::Windows, dir, None);
        assert!(
            windows.contains("1.3 GB to download, then 3.7 GB of disk (5.0 GB while"),
            "{windows}"
        );
        assert!(!windows.contains("PATH"), "{windows}");
        for archive in linux::ARCHIVES {
            let linux = announcement(&Pin::Linux(archive), dir, Some("6.4.4"));
            assert!(linux.contains("GB to download, then 3.7 GB"), "{linux}");
            assert!(
                linux.contains("The Swift 6.4.4 on your PATH stays"),
                "{linux}"
            );
            assert!(linux.contains("COMPOTE_SWIFT"), "{linux}");
        }
    }

    #[test]
    fn the_parts_of_a_file_are_told_apart() {
        let part = |part| downloading("https://example.com/a", part, 5 << 20);
        assert_eq!(part(None), "[Downloading] https://example.com/a (5 MB)");
        assert_eq!(
            part(Some((2, 2))),
            "[Downloading] https://example.com/a (part 2 of 2, 5 MB)"
        );
    }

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
