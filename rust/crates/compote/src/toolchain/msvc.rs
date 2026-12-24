//! Microsoft's C runtime (MSVC) and Windows SDK pieces that Swift needs to compile and link
//! for the Windows host (Package.swift manifests, macros, plugins), fetched from Microsoft's
//! own servers for a user who holds a Visual Studio licence and accepts Microsoft's terms
//! (ADR-66f3). compote never ships or hosts them.
//!
//! Each file below is pinned by the SHA-256 Microsoft publishes for it in the Visual Studio
//! manifest (VisualStudio.vsman, channel 17.14.38010.16); the sizes are the bytes served, which
//! for the two VSIX differ from the manifest's `size`: the MSVC 14.44 CRT headers and the
//! x64 import libraries (`msvcrt.lib`, `vcruntime.lib`, `oldnames.lib`) as VSIX archives, and
//! the Windows SDK 10.0.26100 packages with the cabinets that hold
//! `Include/{ucrt,um,shared,winrt}` (Swift's WinSDK module map needs `winrt/roapi.h`) and
//! `Lib/{ucrt,um}/x64`. About 113 MB to download, unpacked under
//! `<cache>/msvc-<version>-sdk-<version>` in the layout Visual Studio installs them, and given
//! to Swift through `INCLUDE`, `LIB` and the variables a Visual Studio prompt sets.

use std::ffi::OsString;
use std::io::{BufWriter, IsTerminal};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub const MSVC_VERSION: &str = "14.44.35207";
pub const SDK_VERSION: &str = "10.0.26100.0";
/// The licence of Visual Studio Build Tools, which covers the MSVC C runtime.
pub const BUILD_TOOLS_LICENSE: &str = "https://go.microsoft.com/fwlink/?LinkId=2179911";
/// The licence of the Windows SDK.
pub const SDK_LICENSE: &str = "https://learn.microsoft.com/legal/windows-sdk/license";
pub const BUILD_TOOLS: &str = "https://visualstudio.microsoft.com/visual-cpp-build-tools/";
/// Set to `1` to confirm, without being asked, that the user holds a Visual Studio licence and
/// accepts Microsoft's terms: for runs without a terminal.
pub const ACCEPT_VARIABLE: &str = "COMPOTE_ACCEPT_MSVC_LICENSE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A zip archive whose `Contents/` is laid out as Visual Studio installs it.
    Vsix,
    /// A Windows Installer package of the SDK, unpacked as its `KitsRoot` (`Windows Kits\10`).
    Msi,
    /// A cabinet an MSI names in its `Media` table.
    Cab,
}

#[derive(Debug)]
pub struct Piece {
    pub kind: Kind,
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub url: &'static str,
}

pub const PIECES: &[Piece] = &[
    Piece {
        kind: Kind::Vsix,
        name: "Microsoft.VC.14.44.17.14.CRT.Headers.base.vsix",
        size: 2_116_223,
        sha256: "852382a9aa73502b7849c1bcadfb603ba7175c4e8b60e6aba03c7de711d4ece5",
        url: "https://download.visualstudio.microsoft.com/download/pr/c610cd8c-801b-44b8-a80a-82cc382aeb43/852382a9aa73502b7849c1bcadfb603ba7175c4e8b60e6aba03c7de711d4ece5/Microsoft.VC.14.44.17.14.CRT.Headers.base.vsix",
    },
    Piece {
        kind: Kind::Vsix,
        name: "Microsoft.VC.14.44.17.14.CRT.x64.Store.base.vsix",
        size: 27_596_908,
        sha256: "9135b03c0df53c7a0aa9bef7230a1c2ff4263a0ee7baa7e419d034f484f6bb56",
        url: "https://download.visualstudio.microsoft.com/download/pr/67cf767c-5e71-47c2-a54a-cd5631e28942/9135b03c0df53c7a0aa9bef7230a1c2ff4263a0ee7baa7e419d034f484f6bb56/Microsoft.VC.14.44.17.14.CRT.x64.Store.base.vsix",
    },
    Piece {
        kind: Kind::Msi,
        name: "Universal CRT Headers Libraries and Sources-x86_en-us.msi",
        size: 589_824,
        sha256: "34d30c0dd185017dda4f1442bd0a67233feccabe733d9270f0a00e70fc4a497b",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Universal%20CRT%20Headers%20Libraries%20and%20Sources-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "a1e2a83aa8a71c48c742eeaff6e71928.cab",
        size: 27_745_069,
        sha256: "16b0e2c193ca1f6ec10659081b492af23188c5389a167f5dd516e8d5190ef7b1",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/a1e2a83aa8a71c48c742eeaff6e71928.cab",
    },
    Piece {
        kind: Kind::Cab,
        name: "b2f03f34ff83ec013b9e45c7cd8e8a73.cab",
        size: 157_078,
        sha256: "9055eb364ff4d90354454c5a1e2f174aebb37a8710d79bbee90921071be38588",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/b2f03f34ff83ec013b9e45c7cd8e8a73.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK Desktop Headers x64-x86_en-us.msi",
        size: 450_560,
        sha256: "86b2ff056ac52d45cf66bed5989ec4093a495c3ff57de6bbf196ec44d93cbee0",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20Desktop%20Headers%20x64-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "d1de88680a8e53fe75e01e94dc0ed767.cab",
        size: 47_095,
        sha256: "974ff1a4a295a18de7f1e17f86ee8fbd0ee2873370a71ce560e221814e6121ab",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/d1de88680a8e53fe75e01e94dc0ed767.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK Desktop Headers x86-x86_en-us.msi",
        size: 790_528,
        sha256: "a5eb35e4e836294000a72d92d18bb974de35441b1ba6ef6ff3e6a35fb39c702f",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20Desktop%20Headers%20x86-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "2e876dd22fa5e6785f137e3422dd50ec.cab",
        size: 9_232_917,
        sha256: "e1b42d05fb550f843ef12767dacea7e4c1056de690202cf645d28b5b1ffdb352",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/2e876dd22fa5e6785f137e3422dd50ec.cab",
    },
    Piece {
        kind: Kind::Cab,
        name: "07a57cdb41ba28cced14005f087267be.cab",
        size: 103_865,
        sha256: "1ce4cd97ce82e7b00882deb7b0e1e57399ec6f432ed08d84ae3caca1945aeccd",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/07a57cdb41ba28cced14005f087267be.cab",
    },
    Piece {
        kind: Kind::Cab,
        name: "4fe4c8b88812f5339018c0eef95acdb9.cab",
        size: 26_751,
        sha256: "10f4d14676576f731cd9841be48b7dd1a468f087399c84da22fcf4d011aa35aa",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/4fe4c8b88812f5339018c0eef95acdb9.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK Desktop Libs x64-x86_en-us.msi",
        size: 528_384,
        sha256: "07b8711bd09a5d393b44acd893c5a4fb22fb5b209b537fe955d9e4eaa78e1cb5",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20Desktop%20Libs%20x64-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "58314d0646d7e1a25e97c902166c3155.cab",
        size: 16_641_906,
        sha256: "5af04452d9edf7222379c4e4c921c8fb5b44432768ee6250160b817efe151a79",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/58314d0646d7e1a25e97c902166c3155.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK OnecoreUap Headers x64-x86_en-us.msi",
        size: 450_560,
        sha256: "cb9a16e3f2ebd361a2f9203db795e321ef55f1149842f86e940ccef52c1e5fe2",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20OnecoreUap%20Headers%20x64-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "b0656253ef2f688d2982eafa2e73f621.cab",
        size: 32_907,
        sha256: "03f88492c804dbbabf257d905662353522329f988ee9c2e9f1b6d48fcb44db5a",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/b0656253ef2f688d2982eafa2e73f621.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK OnecoreUap Headers x86-x86_en-us.msi",
        size: 495_616,
        sha256: "32592494e62b3dea15a0f1a66084dc2a3b06cb1ad06b9bcb3af2f8b3f69151da",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20OnecoreUap%20Headers%20x86-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "f2e05dfd38ed343d3de77209cf3ecdae.cab",
        size: 1_247_366,
        sha256: "ea067294bf3e4a9ec59520831235a74897210d70ed892f2c5bcf24e2cca6ad8a",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/f2e05dfd38ed343d3de77209cf3ecdae.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK for Windows Store Apps Headers OnecoreUap-x86_en-us.msi",
        size: 471_040,
        sha256: "000706c5007e2427b9b1b6ced1fa21851e17ee53434bdb9897aa46565d172eed",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20for%20Windows%20Store%20Apps%20Headers%20OnecoreUap-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "e89e3dcbb016928c7e426238337d69eb.cab",
        size: 922_291,
        sha256: "7981480b62cab7b75f8827cc92e4a53ecb39fe2abbde30fd76ac24a7f80c4bb6",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/e89e3dcbb016928c7e426238337d69eb.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK for Windows Store Apps Headers-x86_en-us.msi",
        size: 1_064_960,
        sha256: "f03974f3b8ab3539b7242a8b97b2b75faf777685eb507c0bf26b5e45638e65e1",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20for%20Windows%20Store%20Apps%20Headers-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "8125ee239710f33ea485965f76fae646.cab",
        size: 5_798_683,
        sha256: "651a4af712b84feb5ed1e6d49e2e5e7ab24cc4e1395922840a950c21a90dcd7b",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/8125ee239710f33ea485965f76fae646.cab",
    },
    Piece {
        kind: Kind::Cab,
        name: "766c0ffd568bbb31bf7fb6793383e24a.cab",
        size: 8_206_855,
        sha256: "b48082170e255d12da08a2ad924cbc0ad165e748bf0ff3f294760ef0f7c02499",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/766c0ffd568bbb31bf7fb6793383e24a.cab",
    },
    Piece {
        kind: Kind::Msi,
        name: "Windows SDK for Windows Store Apps Libs-x86_en-us.msi",
        size: 528_384,
        sha256: "6e178ba010e8217ec34bedd636190e2b1eacc17c49029989a447b1a1cbc7ac72",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/Windows%20SDK%20for%20Windows%20Store%20Apps%20Libs-x86_en-us.msi",
    },
    Piece {
        kind: Kind::Cab,
        name: "463ad1b0783ebda908fd6c16a4abfe93.cab",
        size: 218_203,
        sha256: "a3f558196dced66916937dd4011780ebf066027a29e2263750b205e550be6dfa",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/463ad1b0783ebda908fd6c16a4abfe93.cab",
    },
    Piece {
        kind: Kind::Cab,
        name: "f9b24c8280986c0683fbceca5326d806.cab",
        size: 7_284_850,
        sha256: "e5254718441412b551fc53efb164dce9e8d0ed9eed356e22d02482d6bb786513",
        url: "https://download.visualstudio.microsoft.com/download/pr/8d9439fc-b60d-44e9-88b6-bae33b111f88/Win11Sdk/Sept2026Servicing26100/WindowsSDK261009457/Installers/f9b24c8280986c0683fbceca5326d806.cab",
    },
];

/// The SDK packages, with the cabinets of each that compote unpacks: headers for every
/// architecture and libraries for x64 (no C++/WinRT, sources, tools or other libraries).
pub const PACKAGES: &[(&str, &[&str])] = &[
    (
        "Universal CRT Headers Libraries and Sources-x86_en-us.msi",
        &[
            "a1e2a83aa8a71c48c742eeaff6e71928.cab",
            "b2f03f34ff83ec013b9e45c7cd8e8a73.cab",
        ],
    ),
    (
        "Windows SDK Desktop Headers x64-x86_en-us.msi",
        &["d1de88680a8e53fe75e01e94dc0ed767.cab"],
    ),
    (
        "Windows SDK Desktop Headers x86-x86_en-us.msi",
        &[
            "07a57cdb41ba28cced14005f087267be.cab",
            "2e876dd22fa5e6785f137e3422dd50ec.cab",
            "4fe4c8b88812f5339018c0eef95acdb9.cab",
        ],
    ),
    (
        "Windows SDK Desktop Libs x64-x86_en-us.msi",
        &["58314d0646d7e1a25e97c902166c3155.cab"],
    ),
    (
        "Windows SDK OnecoreUap Headers x64-x86_en-us.msi",
        &["b0656253ef2f688d2982eafa2e73f621.cab"],
    ),
    (
        "Windows SDK OnecoreUap Headers x86-x86_en-us.msi",
        &["f2e05dfd38ed343d3de77209cf3ecdae.cab"],
    ),
    (
        "Windows SDK for Windows Store Apps Headers OnecoreUap-x86_en-us.msi",
        &["e89e3dcbb016928c7e426238337d69eb.cab"],
    ),
    (
        "Windows SDK for Windows Store Apps Headers-x86_en-us.msi",
        &[
            "766c0ffd568bbb31bf7fb6793383e24a.cab",
            "8125ee239710f33ea485965f76fae646.cab",
        ],
    ),
    (
        "Windows SDK for Windows Store Apps Libs-x86_en-us.msi",
        &[
            "463ad1b0783ebda908fd6c16a4abfe93.cab",
            "f9b24c8280986c0683fbceca5326d806.cab",
        ],
    ),
];

/// `<cache>/msvc-<version>-sdk-<version>`.
pub fn directory() -> Result<PathBuf> {
    Ok(super::directory()?.with_file_name(format!("msvc-{MSVC_VERSION}-sdk-{SDK_VERSION}")))
}

/// Written last: the SHA-256 of every piece, so another list is installed again.
fn stamp() -> String {
    let mut hasher = Sha256::new();
    for piece in PIECES {
        hasher.update(piece.sha256.as_bytes());
        hasher.update(b"\n");
    }
    for (package, cabinets) in PACKAGES {
        hasher.update(package.as_bytes());
        for cabinet in *cabinets {
            hasher.update(cabinet.as_bytes());
        }
    }
    crate::sdk::llvm::hex(&hasher.finalize())
}

const STAMP: &str = ".compote-msvc";

/// The pieces compote installed, when complete.
pub fn installed() -> Option<PathBuf> {
    let dir = directory().ok()?;
    let stamp_file = std::fs::read_to_string(dir.join(STAMP)).ok()?;
    (stamp_file.trim() == stamp()).then_some(dir)
}

/// The variables Swift (clang, lld-link, the Clang importer) reads instead of looking for
/// Visual Studio: `INCLUDE` and `LIB` alone are enough to build, the others keep clang and
/// Swift from searching the machine for another Visual Studio or Windows SDK.
pub fn environment(dir: &Path) -> Vec<(String, OsString)> {
    let vc = dir.join("VC").join("Tools").join("MSVC").join(MSVC_VERSION);
    let kits = dir.join("Windows Kits").join("10");
    let include = kits.join("Include").join(SDK_VERSION);
    let lib = kits.join("Lib").join(SDK_VERSION);
    let join = |paths: Vec<PathBuf>| std::env::join_paths(paths).unwrap_or_default();
    // A trailing separator, as a Visual Studio prompt sets these directories.
    let slash = |path: &Path| {
        let mut s = path.as_os_str().to_owned();
        s.push(std::path::MAIN_SEPARATOR_STR);
        s
    };
    vec![
        (
            "INCLUDE".to_owned(),
            join(vec![
                vc.join("include"),
                include.join("ucrt"),
                include.join("um"),
                include.join("shared"),
            ]),
        ),
        (
            "LIB".to_owned(),
            join(vec![
                vc.join("lib").join("x64"),
                lib.join("ucrt").join("x64"),
                lib.join("um").join("x64"),
            ]),
        ),
        ("VCToolsInstallDir".to_owned(), slash(&vc)),
        ("VCToolsVersion".to_owned(), MSVC_VERSION.into()),
        ("UniversalCRTSdkDir".to_owned(), slash(&kits)),
        ("UCRTVersion".to_owned(), SDK_VERSION.into()),
        ("WindowsSdkDir".to_owned(), slash(&kits)),
        (
            "WindowsSDKVersion".to_owned(),
            format!("{SDK_VERSION}\\").into(),
        ),
    ]
}

/// The `swiftc` flags for host compilations: Swift's Clang importer finds the Windows SDK, into
/// which it maps its `ucrt` and `WinSDK` module maps, from these flags or else from the
/// registry, never from the variables above.
pub fn host_flags(dir: &Path) -> Vec<OsString> {
    let kits = dir.join("Windows Kits").join("10");
    vec![
        "-windows-sdk-root".into(),
        kits.into_os_string(),
        "-windows-sdk-version".into(),
        SDK_VERSION.into(),
    ]
}

/// Whether the user confirmed holding a Visual Studio licence and accepting Microsoft's terms:
/// `accept` (`--accept-msvc-license`), `COMPOTE_ACCEPT_MSVC_LICENSE=1`, or an answer at the
/// terminal. Without a terminal and without either, no.
pub fn consent(accept: bool) -> Result<bool> {
    if accept || std::env::var(ACCEPT_VARIABLE).is_ok_and(|v| v == "1") {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Ok(false);
    }
    println!("{}", notice());
    let answer =
        crate::prompt("Do you hold a Visual Studio licence and accept these terms? [y/N] ")?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn notice() -> String {
    format!(
        "Building on Windows needs Microsoft's C runtime (MSVC {MSVC_VERSION}) and Windows SDK \
         ({SDK_VERSION}) headers and libraries.\n\
         compote can download them from Microsoft's servers (about 113 MB), checked against the \
         SHA-256 Microsoft publishes. Microsoft licenses them:\n\
         \x20 - Visual Studio Build Tools: {BUILD_TOOLS_LICENSE}\n\
         \x20   The C runtime requires a Visual Studio licence; Visual Studio Community is one, free \
         for individuals, open-source work and small organizations.\n\
         \x20 - Windows SDK: {SDK_LICENSE}\n"
    )
}

/// What to do without consent.
pub fn declined() -> String {
    format!(
        "Microsoft's C runtime and Windows SDK were not downloaded. Install Visual Studio Build \
         Tools with the C++ workload ({BUILD_TOOLS}), or confirm a Visual Studio licence with \
         `compote setup --accept-msvc-license` (or {ACCEPT_VARIABLE}=1)."
    )
}

/// Downloads, checks and unpacks every piece into `directory()`, replacing what is there.
pub fn install() -> Result<PathBuf> {
    let dir = directory()?;
    println!(
        "Installing Microsoft's C runtime and Windows SDK into {}",
        dir.display()
    );
    let staging = dir.with_extension("partial");
    super::remove(&staging)?;
    std::fs::create_dir_all(&staging)?;
    if let Err(error) = install_into(&staging) {
        let _ = super::remove(&staging);
        return Err(error);
    }
    std::fs::write(staging.join(STAMP), stamp())?;
    super::remove(&dir)?;
    std::fs::rename(&staging, &dir)
        .with_context(|| format!("Could not move {} to {}", staging.display(), dir.display()))?;
    Ok(dir)
}

fn install_into(dir: &Path) -> Result<()> {
    let download = dir.join(".download");
    std::fs::create_dir_all(&download)?;
    for piece in PIECES {
        let path = download.join(piece.name);
        super::download_checked(piece.url, None, None, piece.size, piece.sha256, &path)?;
        if piece.kind == Kind::Vsix {
            unpack_vsix(&path, dir).with_context(|| format!("Could not unpack {}", piece.name))?;
        }
    }
    let kits = dir.join("Windows Kits").join("10");
    for (package, cabinets) in PACKAGES {
        println!("[Extracting] {package}");
        super::msi::unpack(&download.join(package), "KitsRoot", cabinets, &kits)?;
    }
    std::fs::remove_dir_all(&download)?;
    for needed in [
        dir.join("VC/Tools/MSVC")
            .join(MSVC_VERSION)
            .join("include/vcruntime.h"),
        dir.join("VC/Tools/MSVC")
            .join(MSVC_VERSION)
            .join("lib/x64/msvcrt.lib"),
        kits.join("Include").join(SDK_VERSION).join("ucrt/stdlib.h"),
        kits.join("Include").join(SDK_VERSION).join("um/windows.h"),
        kits.join("Include")
            .join(SDK_VERSION)
            .join("shared/winapifamily.h"),
        kits.join("Include").join(SDK_VERSION).join("winrt/roapi.h"),
        kits.join("Lib").join(SDK_VERSION).join("ucrt/x64/ucrt.lib"),
        kits.join("Lib")
            .join(SDK_VERSION)
            .join("um/x64/kernel32.lib"),
    ] {
        if !needed.is_file() {
            bail!("The unpacked pieces lack {}", needed.display());
        }
    }
    Ok(())
}

/// Writes the files under `Contents/` of the VSIX at `path` into `dir`, without `Contents/`.
fn unpack_vsix(path: &Path, dir: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(relative) = entry.enclosed_name().and_then(|n| contents_path(&n)) else {
            continue;
        };
        let target = dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = BufWriter::new(
            std::fs::File::create(&target)
                .with_context(|| format!("Could not write {}", target.display()))?,
        );
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

/// `Contents/a/b` to `a/b`; `None` outside `Contents/` and for unsafe paths.
fn contents_path(name: &Path) -> Option<PathBuf> {
    let mut components = name.components();
    if components.next() != Some(Component::Normal("Contents".as_ref())) {
        return None;
    }
    let rest: PathBuf = components.collect();
    let safe = !rest.as_os_str().is_empty()
        && rest.components().all(|c| matches!(c, Component::Normal(_)));
    safe.then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn every_package_and_cabinet_is_pinned() {
        for piece in PIECES {
            assert_eq!(piece.sha256.len(), 64, "{}", piece.name);
            assert!(
                piece
                    .sha256
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            );
            assert!(
                piece
                    .url
                    .starts_with("https://download.visualstudio.microsoft.com/"),
                "{}",
                piece.url
            );
            assert!(
                piece.url.ends_with(&piece.name.replace(' ', "%20"))
                    || piece.url.ends_with(piece.name),
                "{}",
                piece.url
            );
        }
        for (package, cabinets) in PACKAGES {
            assert!(
                PIECES
                    .iter()
                    .any(|p| p.kind == Kind::Msi && p.name == *package),
                "{package}"
            );
            for cabinet in *cabinets {
                assert!(
                    PIECES
                        .iter()
                        .any(|p| p.kind == Kind::Cab && p.name == *cabinet),
                    "{cabinet}"
                );
            }
        }
        let total: u64 = PIECES.iter().map(|p| p.size).sum();
        assert!(total < 150 << 20, "{total}");
    }

    #[test]
    fn gives_swift_the_visual_studio_variables() {
        // No drive letter: its colon separates paths on Unix, where join_paths refuses it.
        let env = environment(Path::new("m"));
        let get = |k: &str| env.iter().find(|(key, _)| key == k).unwrap().1.clone();
        let include: Vec<PathBuf> = std::env::split_paths(&get("INCLUDE")).collect();
        assert!(include[0].ends_with("VC/Tools/MSVC/14.44.35207/include"));
        assert!(include[1].ends_with("Windows Kits/10/Include/10.0.26100.0/ucrt"));
        let lib: Vec<PathBuf> = std::env::split_paths(&get("LIB")).collect();
        assert!(lib[0].ends_with("VC/Tools/MSVC/14.44.35207/lib/x64"));
        assert!(lib[2].ends_with("Windows Kits/10/Lib/10.0.26100.0/um/x64"));
        assert_eq!(get("UCRTVersion"), "10.0.26100.0");
        let flags = host_flags(Path::new("m"));
        assert_eq!(flags[0], "-windows-sdk-root");
        assert!(Path::new(&flags[1]).ends_with("Windows Kits/10"));
        assert_eq!(flags[3], SDK_VERSION);
    }

    #[test]
    fn consent_from_the_flag_only_when_not_at_a_terminal() {
        assert!(consent(true).unwrap());
        assert!(declined().contains("--accept-msvc-license"));
        assert!(declined().contains(ACCEPT_VARIABLE));
        assert!(notice().contains(BUILD_TOOLS_LICENSE) && notice().contains(SDK_LICENSE));
    }

    #[test]
    fn unpacks_the_contents_of_a_vsix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.vsix");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            (
                "Contents/VC/Tools/MSVC/14.44.35207/include/vcruntime.h",
                &b"h"[..],
            ),
            ("manifest.json", b"{}"),
            ("_rels/.rels", b""),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
        let out = dir.path().join("out");
        unpack_vsix(&path, &out).unwrap();
        assert_eq!(
            std::fs::read(out.join("VC/Tools/MSVC/14.44.35207/include/vcruntime.h")).unwrap(),
            b"h"
        );
        assert!(!out.join("manifest.json").exists());
        assert_eq!(contents_path(Path::new("Contents/../x")), None);
        assert_eq!(contents_path(Path::new("Other/x")), None);
    }
}
