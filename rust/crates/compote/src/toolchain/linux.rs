//! swift.org's toolchain archives for Linux: one `.tar.gz` per distribution and architecture.
//!
//! Each SHA-256 below was computed from swift.org's archive after checking its detached
//! signature (`<archive>.sig`) against swift.org's release keys
//! (https://www.swift.org/keys/all-keys.asc): "Swift 6.x Release Signing Key".

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::VERSION;

const RELEASE: &str = "https://download.swift.org/swift-6.4.4-release";

/// An archive for one distribution and architecture.
#[derive(Debug)]
pub struct Archive {
    /// swift.org's directory for the platform, `ubuntu2404`.
    pub platform: &'static str,
    /// The platform in the archive's name, `ubuntu24.04`.
    pub name: &'static str,
    /// `x86_64` or `aarch64`.
    pub arch: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl Archive {
    pub fn name(&self) -> String {
        format!(
            "swift-{VERSION}-RELEASE-{}{}.tar.gz",
            self.name,
            self.suffix()
        )
    }

    pub fn url(&self) -> String {
        format!(
            "{RELEASE}/{}{}/swift-{VERSION}-RELEASE/{}",
            self.platform,
            self.suffix(),
            self.name()
        )
    }

    fn suffix(&self) -> &'static str {
        if self.arch == "aarch64" {
            "-aarch64"
        } else {
            ""
        }
    }
}

macro_rules! archive {
    ($platform:literal, $name:literal, $arch:literal, $size:literal, $sha256:literal) => {
        Archive {
            platform: $platform,
            name: $name,
            arch: $arch,
            size: $size,
            sha256: $sha256,
        }
    };
}

pub const ARCHIVES: &[Archive] = &[
    archive!(
        "ubuntu2204",
        "ubuntu22.04",
        "x86_64",
        1_125_024_128,
        "6e6ee0ba923153e37d7475e38e61332089a574db96777c7ef652af6ae1f6bd5c"
    ),
    archive!(
        "ubuntu2204",
        "ubuntu22.04",
        "aarch64",
        1_110_139_208,
        "ae36b1c3bcd95463b7ff0050a94b40ea87599a2463717c31d48b0e13a43b4770"
    ),
    archive!(
        "ubuntu2404",
        "ubuntu24.04",
        "x86_64",
        1_126_350_734,
        "d43c5cd756284117b617ffc7a2bfa262073c2777eb13c26ef5f2fc68b6e28ef6"
    ),
    archive!(
        "ubuntu2404",
        "ubuntu24.04",
        "aarch64",
        1_111_077_322,
        "7c3c966b31d94e26f526cf47d930b2915f7c1019e1090a84051b02eae689c211"
    ),
    archive!(
        "ubuntu2604",
        "ubuntu26.04",
        "x86_64",
        1_123_259_695,
        "4d585ff0964a88f96e9fce4bda9a749b5256533d3353510f6246707099d2db57"
    ),
    archive!(
        "ubuntu2604",
        "ubuntu26.04",
        "aarch64",
        1_103_589_878,
        "04645491cee39843790ae611ad9d1e91734cd62ab26c3a387963926d704f63a6"
    ),
    archive!(
        "debian12",
        "debian12",
        "x86_64",
        1_125_711_927,
        "15e73fd753ee52587b779ecde8bb0635ad96e6eb5fb21d5e6216a41f009b64aa"
    ),
    archive!(
        "debian12",
        "debian12",
        "aarch64",
        1_110_519_287,
        "c11123f707a655aed88a6adac2682ba9be498241272f074bb6366abd721997ab"
    ),
    archive!(
        "debian13",
        "debian13",
        "x86_64",
        1_124_327_533,
        "201f8c92f8e44b1553d0491f6a4eb411f92266c2ff6d875c6293342fdda9e767"
    ),
    archive!(
        "debian13",
        "debian13",
        "aarch64",
        1_104_162_744,
        "8520f7cb0840247df3b9969d69096a3ec4adb01c56a16313a1f9193a344d824b"
    ),
    archive!(
        "fedora41",
        "fedora41",
        "x86_64",
        1_120_557_735,
        "88240d339202f0f23b54248e8837786401e221b622e68fb497b93c2c4cd83a07"
    ),
    archive!(
        "fedora41",
        "fedora41",
        "aarch64",
        1_102_005_240,
        "327fab560d7532f1a8eff840b8102b9e9429c967ab1dd675e50b388851e4ac2d"
    ),
    archive!(
        "amazonlinux2023",
        "amazonlinux2023",
        "x86_64",
        1_161_003_661,
        "d4ab74c864c056eafd79d65605a31c7a724e935ece2f85a6f65252f3e0e15334"
    ),
    archive!(
        "amazonlinux2023",
        "amazonlinux2023",
        "aarch64",
        1_144_004_578,
        "56bf119ee6b5d909a74dc36e2e05750729bac909fbd3c0c84aa303f284e5999b"
    ),
    archive!(
        "ubi9",
        "ubi9",
        "x86_64",
        1_126_140_492,
        "aebe507508ac733fc7d21407eff59ae5f824e4e74d6caadf7b2cc38330ab4136"
    ),
    archive!(
        "ubi9",
        "ubi9",
        "aarch64",
        1_113_305_219,
        "ecfc278fde9d49fc52aa74a39dd5caf591994f31804d1dd9f0b44d212d9c81b4"
    ),
    archive!(
        "ubi10",
        "ubi10",
        "x86_64",
        1_123_832_787,
        "c32f27b43f66de930e0e2957b20bdac41c5453845cc40ceca092e0c8ff48e764"
    ),
    archive!(
        "ubi10",
        "ubi10",
        "aarch64",
        1_103_699_484,
        "9ea233822171cb79d6caaef706ccd0bea29894f9131f0da0c8b89f81ab8281e0"
    ),
];

/// The platform swift.org builds for the distribution `/etc/os-release` describes.
pub fn platform(os_release: &str) -> Option<&'static str> {
    let field = |key: &str| {
        os_release.lines().find_map(|line| {
            let value = line.strip_prefix(key)?.strip_prefix('=')?;
            Some(value.trim().trim_matches('"').to_owned())
        })
    };
    let id = field("ID")?;
    let version = field("VERSION_ID").unwrap_or_default();
    let major = version.split('.').next().unwrap_or_default();
    Some(match (id.as_str(), version.as_str()) {
        ("ubuntu", "22.04") => "ubuntu22.04",
        ("ubuntu", "24.04") => "ubuntu24.04",
        ("ubuntu", "26.04") => "ubuntu26.04",
        ("debian", "12") => "debian12",
        ("debian", "13") => "debian13",
        ("fedora", "41") => "fedora41",
        ("amzn", "2023") => "amazonlinux2023",
        ("rhel" | "rocky" | "almalinux" | "centos", _) if major == "9" => "ubi9",
        ("rhel" | "rocky" | "almalinux" | "centos", _) if major == "10" => "ubi10",
        _ => return None,
    })
}

/// The archive for this distribution (`/etc/os-release`) and architecture.
pub fn archive_for(os_release: &str, arch: &str) -> Result<&'static Archive> {
    let supported = || {
        let mut names: Vec<_> = ARCHIVES.iter().map(|a| a.name).collect();
        names.dedup();
        names.join(", ")
    };
    let Some(platform) = platform(os_release) else {
        bail!(
            "swift.org builds no Swift {VERSION} for this Linux distribution (it builds for {}): \
             install Swift {VERSION} yourself and set COMPOTE_SWIFT, or put it on the PATH",
            supported()
        );
    };
    ARCHIVES
        .iter()
        .find(|a| a.name == platform && a.arch == arch)
        .with_context(|| format!("swift.org builds no Swift {VERSION} for {platform} on {arch}"))
}

/// Downloads `archive`, checks it, and unpacks its top directory into `dir`.
pub fn install(archive: &Archive, dir: &Path) -> Result<()> {
    let download = dir.join(archive.name());
    super::download_checked(
        &archive.url(),
        None,
        None,
        archive.size,
        archive.sha256,
        &download,
    )?;
    println!("[Extracting] {}", archive.name());
    let file = std::fs::File::open(&download)?;
    unpack(file, dir)?;
    std::fs::remove_file(&download)?;
    Ok(())
}

/// Unpacks a `.tar.gz` whose members sit under one top directory into `dir`, without it.
fn unpack(data: impl std::io::Read, dir: &Path) -> Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(data));
    tar.set_preserve_permissions(true);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let Some(relative) = strip_top(&path) else {
            continue;
        };
        let target = dir.join(&relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // A hard link names its target from the archive's top, which `unpack` would take
        // from the current directory.
        if entry.header().entry_type().is_hard_link() {
            let link = entry
                .link_name()?
                .and_then(|l| strip_top(&l))
                .with_context(|| format!("{}: unsafe hard link", path.display()))?;
            std::fs::hard_link(dir.join(link), &target)
                .with_context(|| format!("Could not write {}", target.display()))?;
            continue;
        }
        entry
            .unpack(&target)
            .with_context(|| format!("Could not write {}", target.display()))?;
    }
    Ok(())
}

/// `top/a/b` to `a/b`; `None` for the top directory itself and for unsafe paths.
fn strip_top(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    match components.next()? {
        Component::Normal(_) => {}
        Component::CurDir => match components.next()? {
            Component::Normal(_) => {}
            _ => return None,
        },
        _ => return None,
    }
    let rest: PathBuf = components.collect();
    if rest.as_os_str().is_empty()
        || rest
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU: &str = "PRETTY_NAME=\"Ubuntu 24.04.2 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nID_LIKE=debian\n";

    #[test]
    fn maps_distributions_to_swift_platforms() {
        assert_eq!(platform(UBUNTU), Some("ubuntu24.04"));
        assert_eq!(platform("ID=debian\nVERSION_ID=\"12\"\n"), Some("debian12"));
        assert_eq!(platform("ID=\"rocky\"\nVERSION_ID=\"9.5\"\n"), Some("ubi9"));
        assert_eq!(
            platform("ID=amzn\nVERSION_ID=\"2023\"\n"),
            Some("amazonlinux2023")
        );
        assert_eq!(platform("ID=arch\n"), None);
        assert_eq!(platform(""), None);
    }

    #[test]
    fn every_platform_has_both_architectures() {
        assert_eq!(ARCHIVES.len(), 18);
        for archive in ARCHIVES {
            assert_eq!(archive.sha256.len(), 64, "{}", archive.name());
            for arch in ["x86_64", "aarch64"] {
                assert!(
                    ARCHIVES
                        .iter()
                        .any(|a| a.name == archive.name && a.arch == arch),
                    "{} {arch}",
                    archive.name
                );
            }
        }
    }

    #[test]
    fn picks_the_archive_and_its_url() {
        let archive = archive_for(UBUNTU, "aarch64").unwrap();
        assert_eq!(
            archive.url(),
            "https://download.swift.org/swift-6.4.4-release/ubuntu2404-aarch64/\
             swift-6.4.4-RELEASE/swift-6.4.4-RELEASE-ubuntu24.04-aarch64.tar.gz"
        );
        let x86 = archive_for(UBUNTU, "x86_64").unwrap();
        assert!(
            x86.url().ends_with(
                "/ubuntu2404/swift-6.4.4-RELEASE/swift-6.4.4-RELEASE-ubuntu24.04.tar.gz"
            )
        );
        let error = archive_for("ID=arch\n", "x86_64").unwrap_err();
        assert!(error.to_string().contains("COMPOTE_SWIFT"), "{error:#}");
    }

    #[test]
    fn unpacks_without_the_top_directory() {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, data) in [
            (
                "swift-6.4.4-RELEASE-ubuntu24.04/usr/bin/swift",
                &b"swift"[..],
            ),
            ("swift-6.4.4-RELEASE-ubuntu24.04/usr/lib/a", b"a"),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, path, data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        let dir = tempfile::tempdir().unwrap();
        unpack(&gz.finish().unwrap()[..], dir.path()).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("usr/bin/swift")).unwrap(),
            b"swift"
        );
        assert_eq!(std::fs::read(dir.path().join("usr/lib/a")).unwrap(), b"a");
    }

    #[test]
    fn strips_only_safe_paths() {
        assert_eq!(
            strip_top(Path::new("top/usr/bin")),
            Some(PathBuf::from("usr/bin"))
        );
        assert_eq!(
            strip_top(Path::new("./top/usr")),
            Some(PathBuf::from("usr"))
        );
        assert_eq!(strip_top(Path::new("top")), None);
        assert_eq!(strip_top(Path::new("top/../etc")), None);
        assert_eq!(strip_top(Path::new("/top/usr")), None);
    }
}
