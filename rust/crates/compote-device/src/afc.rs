//! Files of the device over AFC, for the photo library and for the containers of apps:
//! listing, and copies that appear under their name only once complete.

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail};
use idevice::{
    IdeviceError,
    afc::{
        AfcClient,
        errors::AfcError,
        opcode::{AfcFopenMode, AfcOpcode},
        packet::AfcPacket,
    },
};
use sha2::{Digest, Sha256};

/// How long the device gets to answer one request, the largest being a CHUNK of a file.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(60);
/// How much of a file is asked for, and held in memory, at once.
pub(crate) const CHUNK: u64 = 1 << 20;
/// A partial copy untouched for this long was left by a compote that was killed.
pub(crate) const STALE: Duration = Duration::from_secs(60 * 60);

/// A connection to a directory of the device.
pub(crate) struct Afc(pub AfcClient);

impl Afc {
    /// Copies the file `remote` of `size` bytes to `path` through a temporary file beside it,
    /// which goes away whether the copy fails or is dropped halfway. With `sha256`, a copy
    /// that hasn't that hash is an error and leaves nothing.
    pub async fn copy(
        &mut self,
        remote: &str,
        size: u64,
        modified: Option<SystemTime>,
        sha256: Option<&str>,
        path: &Path,
    ) -> Result<()> {
        let part = Part(path.with_file_name(part_name()));
        let writing = || format!("writing {}", part.0.display());
        let mut local = File::create(&part.0).with_context(writing)?;

        let mut hash = sha256.map(|_| Sha256::new());
        self.read(remote, size, |data| {
            if let Some(hash) = &mut hash {
                hash.update(data);
            }
            local.write_all(data).with_context(writing)
        })
        .await?;

        if let (Some(expected), Some(hash)) = (sha256, hash) {
            let found = hex(&hash.finalize());
            if found != expected {
                bail!("{remote} is damaged: its SHA-256 is {found}, not {expected}");
            }
        }
        if let Some(modified) = modified {
            local.set_modified(modified).with_context(writing)?;
        }
        // A file under its final name is taken for complete by the next pull: have its
        // content on the disk first.
        local.sync_all().with_context(writing)?;
        drop(local);
        std::fs::rename(&part.0, path).with_context(|| format!("writing {}", path.display()))
    }

    /// Gives `sink` the `size` bytes of the file `remote`, in chunks.
    pub async fn read(
        &mut self,
        remote: &str,
        size: u64,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let descriptor = self.open(remote, AfcFopenMode::RdOnly).await?;
        let mut left = size;
        let read = loop {
            if left == 0 {
                break Ok(());
            }
            let ask = [descriptor, left.min(CHUNK).to_le_bytes()].concat();
            let data = match self.request(AfcOpcode::Read, ask).await {
                Ok(answer) => answer.payload,
                Err(error) => break Err(error),
            };
            if data.is_empty() || data.len() as u64 > left {
                break Err(anyhow!(IdeviceError::Afc(AfcError::NotEnoughData))
                    .context("its size changed while it was copied"));
            }
            sink(&data)?;
            left -= data.len() as u64;
        };
        match read {
            // The connection is still good: don't leave the file open on the device.
            Err(error) if refused(&error) => {
                let _ = self
                    .request(AfcOpcode::FileClose, descriptor.to_vec())
                    .await;
                return Err(error);
            }
            read => read?,
        }
        self.request(AfcOpcode::FileClose, descriptor.to_vec())
            .await?;
        Ok(())
    }

    /// Copies the directory `remote` to `path`, which must not exist and appears only once
    /// the copy is complete. Returns how many files it holds and their size. Nothing is
    /// renamed or left out: what can't be written here as it is on the device is an error.
    pub async fn copy_dir(&mut self, remote: &str, path: &Path) -> Result<(usize, u64)> {
        if path.symlink_metadata().is_ok() {
            bail!("{} already exists", path.display());
        }
        let part = Part(path.with_file_name(part_name()));
        let (mut files, mut bytes) = (0, 0);
        let mut left = vec![(remote.to_owned(), part.0.clone())];
        while let Some((remote, local)) = left.pop() {
            // Fails if it exists: two names that differ by case only, on Windows.
            std::fs::create_dir(&local).with_context(|| format!("creating {}", local.display()))?;
            for name in self.read_dir(&remote).await? {
                if name == "." || name == ".." {
                    continue;
                }
                let from = format!("{remote}/{name}");
                let to = local.join(local_name(&name));
                if local_name(&name) != name || to.symlink_metadata().is_ok() {
                    bail!("{from:?} can't have the same name on this computer");
                }
                let details = self.attributes(&from).await?;
                let details = details.with_context(|| format!("{from} is gone"))?;
                match attribute(&details, "st_ifmt") {
                    Some("S_IFDIR") => left.push((from, to)),
                    Some("S_IFREG") => {
                        let size = attribute(&details, "st_size")
                            .and_then(|s| s.parse().ok())
                            .with_context(|| format!("the device gave no size for {from}"))?;
                        self.copy(&from, size, None, None, &to)
                            .await
                            .with_context(|| format!("copying {from}"))?;
                        #[cfg(unix)]
                        allow_execution(&to)
                            .with_context(|| format!("writing {}", to.display()))?;
                        files += 1;
                        bytes += size;
                    }
                    kind => bail!("{from} is neither a file nor a directory ({kind:?})"),
                }
            }
        }
        std::fs::rename(&part.0, path).with_context(|| format!("writing {}", path.display()))?;
        Ok((files, bytes))
    }

    /// Writes the file `local` to `remote`, replacing it, and returns its size and SHA-256.
    pub async fn upload(&mut self, local: &Path, remote: &str) -> Result<(u64, String)> {
        let file = File::open(local).with_context(|| format!("reading {}", local.display()))?;
        self.write(file, remote)
            .await
            .with_context(|| format!("copying {} to the device", local.display()))
    }

    /// Writes what `from` holds to `remote`, replacing it, and returns its size and SHA-256.
    pub async fn write(&mut self, mut from: impl Read, remote: &str) -> Result<(u64, String)> {
        let descriptor = self.open(remote, AfcFopenMode::WrOnly).await?;
        let (mut hash, mut size) = (Sha256::new(), 0);
        let mut chunk = vec![0; CHUNK as usize];
        loop {
            let count = from.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            self.send(AfcOpcode::Write, descriptor.to_vec(), chunk[..count].into())
                .await?;
            hash.update(&chunk[..count]);
            size += count as u64;
        }
        self.request(AfcOpcode::FileClose, descriptor.to_vec())
            .await?;
        Ok((size, hex(&hash.finalize())))
    }

    pub async fn make_dir(&mut self, path: &str) -> Result<()> {
        self.request(AfcOpcode::MakeDir, path.into())
            .await
            .with_context(|| format!("creating {path} on the device"))?;
        Ok(())
    }

    /// Removes the directory `path` of the device with what it holds, if it is there.
    pub async fn remove_dir(&mut self, path: &str) -> Result<()> {
        if self.attributes(path).await?.is_some() {
            self.request(AfcOpcode::RemovePathAndContents, path.into())
                .await
                .with_context(|| format!("removing {path} from the device"))?;
        }
        Ok(())
    }

    /// Opens `path` and returns its descriptor.
    async fn open(&mut self, path: &str, mode: AfcFopenMode) -> Result<[u8; 8]> {
        let argument = [&(mode as u64).to_le_bytes(), path.as_bytes()].concat();
        let answer = self.request(AfcOpcode::FileOpen, argument).await?;
        answer
            .header_payload
            .get(..8)
            .and_then(|b| b.try_into().ok())
            .context("the device opened the file without saying which")
    }

    pub async fn read_dir(&mut self, path: &str) -> Result<Vec<String>> {
        let answer = self.request(AfcOpcode::ReadDir, path.into()).await;
        Ok(strings(
            &answer.with_context(|| format!("listing {path}"))?.payload,
        ))
    }

    /// The attributes of `path`, keys and values in turn; None when there is no such file.
    pub async fn attributes(&mut self, path: &str) -> Result<Option<Vec<String>>> {
        match self.request(AfcOpcode::GetFileInfo, path.into()).await {
            Ok(answer) => Ok(Some(strings(&answer.payload))),
            // Deleted on the device since its folder was listed.
            Err(error)
                if matches!(
                    error.downcast_ref(),
                    Some(IdeviceError::Afc(AfcError::ObjectNotFound))
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.context(format!("reading the details of {path}"))),
        }
    }

    async fn request(&mut self, operation: AfcOpcode, argument: Vec<u8>) -> Result<AfcPacket> {
        self.send(operation, argument, Vec::new()).await
    }

    async fn send(
        &mut self,
        operation: AfcOpcode,
        argument: Vec<u8>,
        data: Vec<u8>,
    ) -> Result<AfcPacket> {
        // Not idevice's FileDescriptor: dropped by a cancelled copy, it panics.
        tokio::time::timeout(TIMEOUT, self.0.send_op(operation, argument, data))
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .map_err(Into::into)
    }
}

/// Whether `error` is the device's answer about one file, the connection being still good.
pub(crate) fn refused(error: &anyhow::Error) -> bool {
    match error.downcast_ref() {
        Some(IdeviceError::Afc(error)) => {
            !matches!(error, AfcError::InvalidMagic | AfcError::UnknownOpcode)
        }
        _ => false,
    }
}

/// The NUL-separated strings of an AFC answer.
fn strings(payload: &[u8]) -> Vec<String> {
    payload
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

pub(crate) fn attribute<'a>(attributes: &'a [String], key: &str) -> Option<&'a str> {
    attributes
        .chunks_exact(2)
        .find(|pair| pair[0] == key)
        .map(|pair| pair[1].as_str())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The time `nanoseconds` after the Unix epoch, or before it when negative.
pub(crate) fn time(nanoseconds: i64) -> SystemTime {
    let distance = Duration::from_nanos(nanoseconds.unsigned_abs());
    if nanoseconds < 0 {
        SystemTime::UNIX_EPOCH - distance
    } else {
        SystemTime::UNIX_EPOCH + distance
    }
}

// MARK: - Local files

const PART_PREFIX: &str = ".compote-";
const PART_SUFFIX: &str = ".part";

/// A partial copy, a file or a directory, removed when dropped (and gone by then if it was renamed).
pub(crate) struct Part(pub PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        if std::fs::remove_file(&self.0).is_err() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Makes `path` executable by those who can read it if it is a Mach-O file, as the linker
/// does: AFC doesn't tell the permissions a file has on the device.
#[cfg(unix)]
fn allow_execution(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut file = File::open(path)?;
    let mut magic = Vec::new();
    (&mut file).take(4).read_to_end(&mut magic)?;
    // 64-bit, and universal.
    if matches!(
        magic[..],
        [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe]
    ) {
        let mode = file.metadata()?.permissions().mode();
        file.set_permissions(std::fs::Permissions::from_mode(mode | (mode & 0o444) >> 2))?;
    }
    Ok(())
}

/// The name of this process's partial copy, a file or a directory.
pub(crate) fn part_name() -> String {
    format!("{PART_PREFIX}{}{PART_SUFFIX}", std::process::id())
}

/// Removes the partial copies that killed pulls left in `directory`.
pub(crate) fn remove_stale_parts(directory: &Path) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let stale = || {
            let modified = entry.metadata().and_then(|m| m.modified()).ok()?;
            Some(modified.elapsed().ok()? > STALE)
        };
        if name.starts_with(PART_PREFIX) && name.ends_with(PART_SUFFIX) && stale() == Some(true) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `name`, given by the device, as a single file name every system accepts: it can't
/// designate another directory, a Windows device or an NTFS stream. The same everywhere, so
/// that a directory shared between systems is recognized.
pub fn local_name(name: &str) -> String {
    let mut local: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Windows drops trailing dots and spaces; this also covers "." and "..".
    let kept = local.trim_end_matches(['.', ' ']).len();
    let dropped = local.len() - kept;
    local.truncate(kept);
    local.extend(std::iter::repeat_n('_', dropped));

    let stem = local.split('.').next().unwrap_or_default().trim_end();
    if local.is_empty() || is_windows_device(stem) {
        local.insert(0, '_');
    }
    local
}

fn is_windows_device(stem: &str) -> bool {
    let stem = stem.to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|port| {
        let mut port = port.chars();
        matches!(port.next(), Some('0'..='9' | '¹' | '²' | '³')) && port.next().is_none()
    })
}

#[cfg(test)]
pub(crate) mod fake {
    //! An AFC peer that keeps its files in memory, for reading and writing.

    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// Path to content; None for a directory.
    pub type Tree = Arc<Mutex<BTreeMap<String, Option<Vec<u8>>>>>;

    pub fn tree(files: &[(&str, &[u8])]) -> Tree {
        let mut tree = BTreeMap::from([(String::new(), None)]);
        for (path, content) in files {
            for (i, _) in path.match_indices('/').skip(1) {
                tree.insert(path[..i].to_owned(), None);
            }
            tree.insert((*path).to_owned(), Some(content.to_vec()));
        }
        Arc::new(Mutex::new(tree))
    }

    /// A connection to a device that holds `tree`, and refuses writes past `capacity` bytes.
    pub fn afc(tree: Tree, capacity: usize) -> Afc {
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut header = [0u8; 40];
            let (mut open, mut position) = (String::new(), 0);
            while theirs.read_exact(&mut header).await.is_ok() {
                let field =
                    |i: usize| u64::from_le_bytes(header[i * 8..i * 8 + 8].try_into().unwrap());
                let mut argument = vec![0; field(1) as usize - 40];
                theirs.read_exact(&mut argument).await.unwrap();
                let data = argument.split_off(field(2) as usize - 40);
                let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
                let status = |code: u64| (AfcOpcode::Status, code.to_le_bytes().to_vec(), vec![]);
                let (answer, fields, payload) = {
                    let mut tree = tree.lock().unwrap();
                    // RemovePathAndContents, which idevice doesn't convert.
                    if field(4) == 0x22 {
                        let path = text(&argument);
                        tree.retain(|p, _| *p != path && !p.starts_with(&format!("{path}/")));
                        status(0)
                    } else {
                        match AfcOpcode::try_from(field(4)).unwrap() {
                            AfcOpcode::GetFileInfo => match tree.get(&text(&argument)) {
                                None => status(8),
                                Some(entry) => {
                                    let (kind, size) = match entry {
                                        None => ("S_IFDIR", 64),
                                        Some(content) => ("S_IFREG", content.len()),
                                    };
                                    let answer = format!("st_size\0{size}\0st_ifmt\0{kind}\0");
                                    (AfcOpcode::Data, vec![], answer.into_bytes())
                                }
                            },
                            AfcOpcode::ReadDir => {
                                let parent = format!("{}/", text(&argument));
                                let mut names = vec![".", ".."];
                                names.extend(
                                    tree.keys()
                                        .filter_map(|p| p.strip_prefix(&parent))
                                        .filter(|n| !n.contains('/')),
                                );
                                (AfcOpcode::Data, vec![], names.join("\0").into_bytes())
                            }
                            AfcOpcode::MakeDir => {
                                tree.insert(text(&argument), None);
                                status(0)
                            }
                            AfcOpcode::FileOpen => {
                                (open, position) = (text(&argument[8..]), 0);
                                if argument[0] == AfcFopenMode::WrOnly as u8 {
                                    tree.insert(open.clone(), Some(vec![]));
                                }
                                (AfcOpcode::FileOpenRes, vec![7; 8], vec![])
                            }
                            AfcOpcode::Read => {
                                let content = tree[&open].as_ref().unwrap();
                                let asked =
                                    u64::from_le_bytes(argument[8..].try_into().unwrap()) as usize;
                                let end = content.len().min(position + asked);
                                let chunk = content[position..end].to_vec();
                                position = end;
                                (AfcOpcode::Data, vec![], chunk)
                            }
                            AfcOpcode::Write => {
                                let content = tree.get_mut(&open).unwrap().as_mut().unwrap();
                                if content.len() + data.len() > capacity {
                                    status(18)
                                } else {
                                    content.extend(data);
                                    status(0)
                                }
                            }
                            AfcOpcode::FileClose => status(0),
                            other => panic!("unexpected {other:?}"),
                        }
                    }
                };
                let fields_end = 40 + fields.len() as u64;
                let mut packet = Vec::new();
                for value in [
                    idevice::afc::MAGIC,
                    fields_end + payload.len() as u64,
                    fields_end,
                    field(3),
                    answer as u64,
                ] {
                    packet.extend(value.to_le_bytes());
                }
                packet.extend(fields);
                packet.extend(payload);
                if theirs.write_all(&packet).await.is_err() {
                    return;
                }
            }
        });
        Afc(AfcClient::new(idevice::Idevice::new(
            Box::new(ours),
            "test",
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_directory_is_copied_whole_or_not_at_all() {
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("Hello.app");
        let tree = fake::tree(&[
            ("/tmp/copy/Hello", b"\xcf\xfa\xed\xfe..."),
            ("/tmp/copy/Frameworks/A.framework/A", b"lib"),
            ("/tmp/copy/PlugIns/B.appex/Info.plist", b"plist"),
            ("/tmp/copy/PlugIns/B.appex/B", b"\xca\xfe\xba\xbe"),
            ("/tmp/copy/empty", b""),
        ]);
        let mut afc = fake::afc(tree.clone(), usize::MAX);
        let copied = afc.copy_dir("/tmp/copy", &path).await.unwrap();
        assert_eq!(copied, (5, 19));
        let main = std::fs::read(path.join("Hello")).unwrap();
        assert_eq!(main, b"\xcf\xfa\xed\xfe...");
        #[cfg(unix)]
        for (file, executable) in [
            ("Hello", true),
            ("PlugIns/B.appex/B", true),
            ("PlugIns/B.appex/Info.plist", false),
            ("empty", false),
        ] {
            use std::os::unix::fs::PermissionsExt;
            let mode = path.join(file).metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o100 != 0, executable, "{file}");
        }
        let library = path.join("Frameworks/A.framework/A");
        assert_eq!(std::fs::read(library).unwrap(), b"lib");

        // What is there is never replaced.
        let error = afc.copy_dir("/tmp/copy", &path).await.unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");

        // A name that leaves the directory, or that can't be kept, stops the copy.
        for name in ["..\\evil", "a:b", "NUL"] {
            let tree = fake::tree(&[("/tmp/copy/Hello", b"binary")]);
            let bad = format!("/tmp/copy/{name}");
            tree.lock().unwrap().insert(bad, Some(b"x".to_vec()));
            let error = fake::afc(tree, usize::MAX)
                .copy_dir("/tmp/copy", &out.path().join("Other.app"))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("same name"), "{error}");
        }
        assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
    }
}
