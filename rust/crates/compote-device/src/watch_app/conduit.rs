//! The wire format of `com.apple.streaming_zip_conduit`: a plist, then a zip stream of stored
//! files led by a plist that counts them, ended by the bare signature of a central directory.
//!
//! After go-ios's `zipconduit` (MIT, (c) Daniel Paulus) and isideload's `watch_install.rs`
//! (pull request 22, MIT), which installed a watch app this way.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use plist::{Dictionary, Value};

use super::wire::dict;

const METADATA: &str = "META-INF/com.apple.ZipMetadata.plist";
pub const END: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
/// The time stamp and owner fields Xcode sends.
const EXTRA: [u8; 32] = [
    0x55, 0x54, 0x0d, 0x00, 0x07, 0xf3, 0xa2, 0xec, 0x60, 0xf6, 0xa2, 0xec, 0x60, 0xf3, 0xa2, 0xec,
    0x60, 0x75, 0x78, 0x0b, 0x00, 0x01, 0x04, 0xf5, 0x01, 0x00, 0x00, 0x04, 0x14, 0x00, 0x00, 0x00,
];

/// A signed watch app, read before anything is sent.
pub struct App {
    pub bundle_id: String,
    folder: String,
    /// Path in the zip, contents.
    files: Vec<(String, Vec<u8>)>,
}

impl App {
    pub fn read(path: &Path) -> Result<Self> {
        let folder = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.ends_with(".app") && path.is_dir())
            .with_context(|| format!("{} is not an .app folder", path.display()))?
            .to_string();
        let info: Dictionary = plist::from_file(path.join("Info.plist"))
            .with_context(|| format!("reading the Info.plist of {folder}"))?;
        let platforms = info.get("CFBundleSupportedPlatforms");
        let for_watch = platforms
            .and_then(|list| list.as_array())
            .is_some_and(|list| list.iter().any(|p| p.as_string() == Some("WatchOS")));
        if !for_watch {
            bail!("{folder} is not built for a watch");
        }
        if !path.join("embedded.mobileprovision").is_file() {
            bail!("{folder} is not signed: it has no embedded.mobileprovision");
        }
        let bundle_id = info
            .get("CFBundleIdentifier")
            .and_then(|id| id.as_string())
            .context("the Info.plist has no CFBundleIdentifier")?
            .to_string();
        let mut paths = Vec::new();
        collect(path, &mut paths)?;
        paths.sort();
        let mut files = Vec::new();
        for file in paths {
            let inside = file.strip_prefix(path)?.to_str().context("a file name")?;
            let name = format!("Payload/{folder}/{}", inside.replace('\\', "/"));
            files.push((name, fs::read(&file)?));
        }
        Ok(App {
            bundle_id,
            folder,
            files,
        })
    }

    /// Tells one build from another, signature included.
    pub fn build(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.files.hash(&mut hasher);
        hasher.finish()
    }

    pub fn request(&self) -> Dictionary {
        let options = dict([
            ("DisableDeltaTransfer", 1.into()),
            (
                "InstallDeltaTypeKey",
                "InstallDeltaTypeSparseIPAFiles".into(),
            ),
            ("IsUserInitiated", 1.into()),
            ("PackageType", "Customer".into()),
            ("PreferWifi", 1.into()),
        ]);
        dict([
            ("InstallOptionsDictionary", Value::Dictionary(options)),
            ("InstallTransferredDirectory", 1.into()),
            (
                "MediaSubdir",
                format!("PublicStaging/{}.ipa", self.folder).into(),
            ),
            ("UserInitiatedTransfer", 0.into()),
        ])
    }

    /// The zip stream.
    pub fn stream(&self) -> Result<Vec<u8>> {
        let size: usize = self.files.iter().map(|(_, data)| data.len()).sum();
        let metadata = dict([
            ("RecordCount", u64::try_from(self.files.len() + 2)?.into()),
            ("StandardDirectoryPerms", 0o40755.into()),
            // 0o100644, as the signed 16-bit number Xcode sends.
            ("StandardFilePerms", (-32348).into()),
            ("TotalUncompressedBytes", u64::try_from(size)?.into()),
            ("Version", 2.into()),
        ]);
        let mut xml = Vec::new();
        plist::to_writer_xml(&mut xml, &metadata)?;
        let mut stream = entry("META-INF/", &[])?;
        stream.extend(entry(METADATA, &xml)?);
        for (name, data) in &self.files {
            stream.extend(entry(name, data)?);
        }
        stream.extend(END);
        Ok(stream)
    }
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for item in fs::read_dir(directory)? {
        let item = item?;
        let kind = item.file_type()?;
        if kind.is_dir() {
            collect(&item.path(), files)?;
        } else if kind.is_file() {
            files.push(item.path());
        } else {
            bail!("{} is a link: not supported", item.path().display());
        }
    }
    Ok(())
}

/// The header of a stored file, and its contents.
fn entry(name: &str, data: &[u8]) -> Result<Vec<u8>> {
    let size = u32::try_from(data.len()).context("a file is too large")?;
    let mut bytes = b"PK\x03\x04".to_vec();
    // Version, flags, method, time, date.
    for field in [20u16, 0, 0, 0xbdef, 0x52ec] {
        bytes.extend(field.to_le_bytes());
    }
    for field in [crc32(data), size, size] {
        bytes.extend(field.to_le_bytes());
    }
    for length in [name.len(), EXTRA.len()] {
        bytes.extend(u16::try_from(length)?.to_le_bytes());
    }
    bytes.extend(name.as_bytes());
    bytes.extend(EXTRA);
    bytes.extend(data);
    Ok(bytes)
}

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}
