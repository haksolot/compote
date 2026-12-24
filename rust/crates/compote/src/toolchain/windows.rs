//! swift.org's toolchain for Windows, unpacked from its installer without running it.
//!
//! `swift-<version>-RELEASE-windows10.exe` is a WiX bundle: the Burn engine, then cabinets
//! ("containers") appended to it. Its manifest names three: the toolchain with assertions,
//! the toolchain without, and the shared one (runtime, platform SDKs). compote downloads only
//! the bytes of the last two, with HTTP ranges, checks each against its SHA-256, takes the
//! Windows Installer packages and cabinets it needs out of them and unpacks those under
//! compote's directory as the installer's `INSTALLROOT` (`%LOCALAPPDATA%\Programs\Swift`).
//! Nothing is installed in Windows: no registry, no Add/Remove Programs entry, no
//! environment variable.
//!
//! The SHA-256 of each container was computed from the installer whose Authenticode
//! signature Windows verified; each container also matched the SHA-512 the signed bundle's
//! own manifest gives for it.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::{Source, Swift, VERSION};

const INSTALLER: &str = "https://download.swift.org/swift-6.4.4-release/windows10/\
                         swift-6.4.4-RELEASE/swift-6.4.4-RELEASE-windows10.exe";
/// The toolchain's directory under `Toolchains`: the build without assertions.
pub const TOOLCHAIN: &str = "6.4.4+NoAsserts";

/// A cabinet appended to the installer, and the members compote takes from it: the bundle's
/// `SourcePath` of each payload, and the payload's file name.
pub struct Container {
    pub name: &'static str,
    pub offset: u64,
    pub size: u64,
    pub sha256: &'static str,
    pub members: &'static [(&'static str, &'static str)],
}

pub const CONTAINERS: [Container; 2] = [
    Container {
        name: "NoAssertsToolchainContainer",
        offset: 0x0014_0818 + 841_137_442,
        size: 684_858_094,
        sha256: "babc9dfd87003485bb40bb4aa47b0627bc28b5d85628bf59f3fd77e40a9b5947",
        members: &[
            ("a4", "bld.noasserts.msi"),
            ("a5", "cli.noasserts.msi"),
            ("a6", "dbg.noasserts.msi"),
            ("a7", "ide.noasserts.msi"),
            ("a17", "bld.noasserts.cab"),
            ("a18", "cli.noasserts.cab"),
            ("a19", "dbg.noasserts.cab"),
            ("a20", "ide.noasserts.cab"),
        ],
    },
    Container {
        name: "SharedContainer",
        offset: 0x0014_0818 + 841_137_442 + 684_858_094,
        size: 573_424_748,
        sha256: "824116af4c67ab4e5b079dc000cfaa6dace0221a963043d0dbef69672441eaa4",
        members: &[
            ("a8", "python.msi"),
            ("a10", "rtl.amd64.msi"),
            ("a12", "windows.msi"),
            ("a21", "python.cab"),
            ("a23", "rtl.amd64.cab"),
            ("a29", "windows.cab"),
            ("a31", "sdk.windows.x64.cab"),
        ],
    },
];

/// The packages unpacked, with the cabinets of each that compote takes: the build tools
/// (compiler, linker), the command line tools (SwiftPM), the IDE tools, the runtime and the
/// Windows platform for x86_64 hosts (the arm64 and x86 SDKs and Android stay out). The
/// debugger is for `compote debug`; liblldb loads the Python of the installer, which it finds
/// beside the toolchain, and does not start without it. The IDE package holds the toolchain's own `FoundationXML` and `swiftRegexBuilder`
/// assemblies, without which `swift-package.exe` and `swift-build.exe` do not start
/// (Windows error 14001, side-by-side configuration).
pub const PACKAGES: [(&str, &[&str]); 7] = [
    ("bld.noasserts.msi", &["bld.noasserts.cab"]),
    ("cli.noasserts.msi", &["cli.noasserts.cab"]),
    ("ide.noasserts.msi", &["ide.noasserts.cab"]),
    ("dbg.noasserts.msi", &["dbg.noasserts.cab"]),
    ("python.msi", &["python.cab"]),
    ("rtl.amd64.msi", &["rtl.amd64.cab"]),
    ("windows.msi", &["windows.cab", "sdk.windows.x64.cab"]),
];

/// The containers and the packages taken from them: an install from another list is redone.
pub fn stamp() -> String {
    CONTAINERS
        .iter()
        .map(|c| c.sha256)
        .chain(PACKAGES.iter().map(|(package, _)| *package))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn describe() -> String {
    format!("swift-{VERSION}-RELEASE-windows10.exe, without assertions")
}

/// The toolchain unpacked in `dir`, with what it needs to run: its own directories on the
/// `PATH` for the DLLs, and `SDKROOT`, which the installer would set, for the Windows SDK.
pub fn swift(dir: &Path) -> Swift {
    let toolchain = dir
        .join("Toolchains")
        .join(TOOLCHAIN)
        .join("usr")
        .join("bin");
    let runtime = dir.join("Runtimes").join(VERSION).join("usr").join("bin");
    let sdk = dir
        .join("Platforms")
        .join(VERSION)
        .join("Windows.platform")
        .join("Developer")
        .join("SDKs")
        .join("Windows.sdk");
    Swift {
        exe: toolchain.join("swift.exe"),
        path: vec![toolchain, runtime],
        env: std::iter::once(("SDKROOT".to_owned(), sdk.into_os_string()))
            .chain(
                super::msvc::installed()
                    .map(|dir| super::msvc::environment(&dir))
                    .unwrap_or_default(),
            )
            .collect(),
        source: Source::Compote,
        host_flags: super::msvc::installed()
            .map(|dir| super::msvc::host_flags(&dir))
            .unwrap_or_default(),
    }
}

/// Downloads the containers, takes the packages out of them and unpacks them into `dir`.
pub fn install(dir: &Path) -> Result<()> {
    let download = dir.join(".download");
    std::fs::create_dir_all(&download)?;
    for (n, container) in CONTAINERS.iter().enumerate() {
        let path = download.join(format!("{}.cab", container.name));
        super::download_checked(
            INSTALLER,
            Some((n + 1, CONTAINERS.len())),
            Some((container.offset, container.size)),
            container.size,
            container.sha256,
            &path,
        )?;
        take_members(&path, container.members, &download)
            .with_context(|| format!("Could not read {} of the installer", container.name))?;
        std::fs::remove_file(&path)?;
    }
    for (package, cabinets) in PACKAGES {
        println!("[Extracting] {package}");
        let n = super::msi::unpack(&download.join(package), "INSTALLROOT", cabinets, dir)?;
        if n == 0 {
            bail!("{package} gave no file");
        }
    }
    std::fs::remove_dir_all(&download)?;
    Ok(())
}

/// Writes the `members` (source path, file name) of the cabinet at `path` into `dir`.
fn take_members(path: &Path, members: &[(&str, &str)], dir: &Path) -> Result<()> {
    let wanted: HashMap<&str, &str> = members.iter().copied().collect();
    let mut seen = Vec::new();
    super::cab::extract_file(path, |entry| {
        let Some(name) = wanted.get(entry.name.as_str()) else {
            return Ok(None);
        };
        seen.push(entry.name.clone());
        let target = dir.join(name);
        let file = std::fs::File::create(&target)
            .with_context(|| format!("Could not write {}", target.display()))?;
        Ok(Some(BufWriter::new(file)))
    })?;
    let missing: Vec<&str> = members
        .iter()
        .map(|(source, _)| *source)
        .filter(|source| !seen.iter().any(|s| s == source))
        .collect();
    if !missing.is_empty() {
        bail!("no {}", missing.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_follow_each_other() {
        assert_eq!(
            CONTAINERS[0].offset + CONTAINERS[0].size,
            CONTAINERS[1].offset
        );
        for container in &CONTAINERS {
            assert_eq!(container.sha256.len(), 64, "{}", container.name);
        }
    }

    #[test]
    fn every_package_and_cabinet_comes_from_a_container() {
        let members: Vec<&str> = CONTAINERS
            .iter()
            .flat_map(|c| c.members.iter().map(|(_, name)| *name))
            .collect();
        for (package, cabinets) in PACKAGES {
            assert!(members.contains(&package), "{package}");
            for cabinet in cabinets {
                assert!(members.contains(cabinet), "{cabinet}");
            }
        }
    }

    #[test]
    fn runs_the_unpacked_toolchain_with_its_runtime_and_sdk() {
        let dir = Path::new("/c");
        let swift = swift(dir);
        assert!(
            swift
                .exe
                .ends_with("Toolchains/6.4.4+NoAsserts/usr/bin/swift.exe")
        );
        assert!(swift.path[1].ends_with("Runtimes/6.4.4/usr/bin"));
        let sdkroot = &swift.env.iter().find(|(k, _)| k == "SDKROOT").unwrap().1;
        assert!(
            Path::new(sdkroot)
                .ends_with("Platforms/6.4.4/Windows.platform/Developer/SDKs/Windows.sdk")
        );
    }

    #[test]
    fn takes_the_members_of_a_container() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cab");
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::None);
        folder.add_file("a0");
        folder.add_file("a4");
        let mut writer = builder
            .build(std::fs::File::create(&path).unwrap())
            .unwrap();
        for content in [&b"asserts"[..], b"no asserts"] {
            std::io::Write::write_all(&mut writer.next_file().unwrap().unwrap(), content).unwrap();
        }
        writer.finish().unwrap();
        take_members(&path, &[("a4", "bld.msi")], dir.path()).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("bld.msi")).unwrap(),
            b"no asserts"
        );
        let error = take_members(&path, &[("a9", "x.msi")], dir.path()).unwrap_err();
        assert!(error.to_string().contains("a9"), "{error:#}");
    }

    /// Unpacks the packages swift.org's installer left in `%LOCALAPPDATA%\Package Cache` on
    /// this machine: `cargo test -p compote toolchain::windows -- --ignored`.
    #[test]
    #[ignore]
    fn unpacks_the_runtime_package() {
        let Some(cache) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let cache = Path::new(&cache).join("Package Cache");
        let Some(msi) = std::fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join("rtl.amd64.msi"))
            .find(|p| p.is_file())
        else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let n =
            super::super::msi::unpack(&msi, "INSTALLROOT", &["rtl.amd64.cab"], dir.path()).unwrap();
        assert!(n > 10, "{n}");
        assert!(
            dir.path()
                .join("Runtimes/6.4.4/usr/bin/swiftCore.dll")
                .is_file()
        );
    }
}
