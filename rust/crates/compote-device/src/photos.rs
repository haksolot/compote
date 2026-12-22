//! The photo library: the photos and videos of /DCIM, listed and copied over AFC, through
//! lockdown on USB and through its shim in the tunnel over Wi-Fi. Every request made here
//! reads: nothing is written to or deleted from the device.

use std::{
    collections::HashSet,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail};
use idevice::{
    IdeviceError, IdeviceService, RsdService,
    afc::{
        AfcClient,
        errors::AfcError,
        opcode::{AfcFopenMode, AfcOpcode},
        packet::AfcPacket,
    },
};

use crate::Link;

const DCIM: &str = "/DCIM";
/// How long the device gets to answer one request, the largest being a CHUNK of a file.
const TIMEOUT: Duration = Duration::from_secs(60);
/// How much of a file is asked for, and held in memory, at once.
const CHUNK: u64 = 1 << 20;
/// A partial copy untouched for this long was left by a compote that was killed.
const STALE: Duration = Duration::from_secs(60 * 60);

/// A file of the photo library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    /// The folder of /DCIM it is in, such as `100APPLE`.
    pub folder: String,
    pub name: String,
    pub size: u64,
    pub modified: SystemTime,
}

impl MediaFile {
    /// Its path under /DCIM.
    pub fn path(&self) -> String {
        format!("{}/{}", self.folder, self.name)
    }
}

/// Which files of the library to take.
#[derive(Debug, Clone, Copy, Default)]
pub struct Selection {
    /// Only those modified at or after this time.
    pub since: Option<SystemTime>,
    /// Only the most recent ones, this many.
    pub limit: Option<usize>,
}

impl Selection {
    /// The files selected, newest first.
    fn apply(self, mut files: Vec<MediaFile>) -> Vec<MediaFile> {
        if let Some(since) = self.since {
            files.retain(|f| f.modified >= since);
        }
        files.sort_by(|a, b| {
            (b.modified, &b.folder, &b.name).cmp(&(a.modified, &a.folder, &a.name))
        });
        files.truncate(self.limit.unwrap_or(usize::MAX));
        files
    }
}

/// What a pull did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pulled {
    pub copied: usize,
    pub bytes: u64,
    /// Already there with the same size.
    pub skipped: usize,
    /// The files the device refused to give, and why.
    pub failed: Vec<(String, String)>,
}

/// A connection to the device's photo library.
pub struct Photos {
    afc: AfcClient,
}

impl Link {
    pub async fn photos(&mut self) -> Result<Photos> {
        let connect = async {
            match self {
                Link::Usb(provider) => AfcClient::connect(provider).await,
                Link::Wifi { handle, handshake } => AfcClient::connect_rsd(handle, handshake).await,
            }
        };
        let afc = tokio::time::timeout(TIMEOUT, connect)
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .context("can't reach the device's file service")?;
        Ok(Photos { afc })
    }
}

impl Photos {
    /// The photos and videos `selection` takes, newest first. Each one's details are a
    /// request of their own, so `on_read` is told how many of how many were read.
    pub async fn list(
        &mut self,
        selection: Selection,
        on_read: impl FnMut(usize, usize),
    ) -> Result<Vec<MediaFile>> {
        Ok(self.select(selection, on_read).await?.0)
    }

    /// The files to copy for `selection`: what `list` gives, and the .AAE files that hold the
    /// edits of those photos.
    pub async fn list_with_edits(
        &mut self,
        selection: Selection,
        on_read: impl FnMut(usize, usize),
    ) -> Result<Vec<MediaFile>> {
        let (mut files, edits) = self.select(selection, on_read).await?;
        let photos: HashSet<_> = files
            .iter()
            .map(|f| photo_key(&f.folder, &f.name))
            .collect();
        for (folder, name) in edits {
            if photos.contains(&photo_key(&folder, &name)) {
                files.extend(self.details(folder, name).await?);
            }
        }
        Ok(files)
    }

    /// The selected photos and videos, and the folder and name of every .AAE file.
    async fn select(
        &mut self,
        selection: Selection,
        mut on_read: impl FnMut(usize, usize),
    ) -> Result<(Vec<MediaFile>, Vec<(String, String)>)> {
        let (mut media, mut edits) = (Vec::new(), Vec::new());
        for folder in self.read_dir(DCIM).await? {
            if folder.starts_with('.') || !self.is_folder(&format!("{DCIM}/{folder}")).await? {
                continue;
            }
            for name in self.read_dir(&format!("{DCIM}/{folder}")).await? {
                if name.starts_with('.') {
                    continue;
                }
                let list = if is_edits(&name) {
                    &mut edits
                } else {
                    &mut media
                };
                list.push((folder.clone(), name));
            }
        }
        let total = media.len();
        let mut files = Vec::new();
        for (index, (folder, name)) in media.into_iter().enumerate() {
            files.extend(self.details(folder, name).await?);
            on_read(index + 1, total);
        }
        Ok((selection.apply(files), edits))
    }

    /// Copies `files` into their folder's directory under `out`, one at a time. A file
    /// already there with the same size is skipped, and no existing file is replaced.
    /// `on_copy` receives each file about to be copied, with its rank among `files`.
    ///
    /// Stops at the first error of the connection or of this computer; a file the device
    /// refuses is reported in the result.
    pub async fn pull(
        &mut self,
        files: &[MediaFile],
        out: &Path,
        mut on_copy: impl FnMut(usize, &MediaFile),
    ) -> Result<Pulled> {
        let mut pulled = Pulled::default();
        let mut taken = HashSet::new();
        let mut prepared = HashSet::new();
        for (index, file) in files.iter().enumerate() {
            let directory = out.join(local_name(&file.folder));
            if prepared.insert(directory.clone()) {
                std::fs::create_dir_all(&directory)
                    .with_context(|| format!("creating {}", directory.display()))?;
                remove_stale_parts(&directory);
            }
            let Some(path) = destination(&directory, file, &mut taken)? else {
                pulled.skipped += 1;
                continue;
            };
            on_copy(index + 1, file);
            match self.copy(file, &directory, &path).await {
                Ok(()) => {
                    pulled.copied += 1;
                    pulled.bytes += file.size;
                }
                Err(error) if refused(&error) => {
                    pulled.failed.push((file.path(), format!("{error:#}")));
                }
                Err(error) => {
                    return Err(error.context(format!(
                        "copying {} ({} copied before it)",
                        file.path(),
                        pulled.copied
                    )));
                }
            }
        }
        Ok(pulled)
    }

    /// Copies `file` to `path` through a temporary file of `directory`, which goes away
    /// whether the copy fails or is dropped halfway.
    async fn copy(&mut self, file: &MediaFile, directory: &Path, path: &Path) -> Result<()> {
        let part =
            Part(directory.join(format!("{PART_PREFIX}{}{PART_SUFFIX}", std::process::id())));
        let writing = || format!("writing {}", part.0.display());
        let mut local = File::create(&part.0).with_context(writing)?;

        let mut open = (AfcFopenMode::RdOnly as u64).to_le_bytes().to_vec();
        open.extend(format!("{DCIM}/{}", file.path()).as_bytes());
        let answer = self.request(AfcOpcode::FileOpen, open).await?;
        let descriptor: [u8; 8] = answer
            .header_payload
            .get(..8)
            .and_then(|b| b.try_into().ok())
            .context("the device opened the file without saying which")?;

        let mut left = file.size;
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
            local.write_all(&data).with_context(writing)?;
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

        local.set_modified(file.modified).with_context(writing)?;
        // A file under its final name is taken for complete by the next pull: have its
        // content on the disk first.
        local.sync_all().with_context(writing)?;
        drop(local);
        std::fs::rename(&part.0, path).with_context(|| format!("writing {}", path.display()))
    }

    async fn read_dir(&mut self, path: &str) -> Result<Vec<String>> {
        let answer = self.request(AfcOpcode::ReadDir, path.into()).await;
        Ok(strings(
            &answer.with_context(|| format!("listing {path}"))?.payload,
        ))
    }

    async fn is_folder(&mut self, path: &str) -> Result<bool> {
        let details = self.attributes(path).await?;
        Ok(details.is_some_and(|d| attribute(&d, "st_ifmt") == Some("S_IFDIR")))
    }

    /// The details of a regular file; None for anything else, or when it is gone.
    async fn details(&mut self, folder: String, name: String) -> Result<Option<MediaFile>> {
        let path = format!("{DCIM}/{folder}/{name}");
        let Some(details) = self.attributes(&path).await? else {
            return Ok(None);
        };
        if attribute(&details, "st_ifmt") != Some("S_IFREG") {
            return Ok(None);
        }
        let number = |key| attribute(&details, key).and_then(|v| v.parse::<i64>().ok());
        let (Some(size), Some(modified)) = (
            number("st_size").and_then(|s| u64::try_from(s).ok()),
            number("st_mtime"),
        ) else {
            bail!("the device gave no size or date for {path}");
        };
        Ok(Some(MediaFile {
            folder,
            name,
            size,
            modified: time(modified),
        }))
    }

    /// The attributes of `path`, keys and values in turn; None when there is no such file.
    async fn attributes(&mut self, path: &str) -> Result<Option<Vec<String>>> {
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
        // Not idevice's FileDescriptor: dropped by a cancelled copy, it panics.
        tokio::time::timeout(TIMEOUT, self.afc.send_op(operation, argument, Vec::new()))
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .map_err(Into::into)
    }
}

/// Whether `error` is the device's answer about one file, the connection being still good.
fn refused(error: &anyhow::Error) -> bool {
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

fn attribute<'a>(attributes: &'a [String], key: &str) -> Option<&'a str> {
    attributes
        .chunks_exact(2)
        .find(|pair| pair[0] == key)
        .map(|pair| pair[1].as_str())
}

/// The time `nanoseconds` after the Unix epoch, or before it when negative.
fn time(nanoseconds: i64) -> SystemTime {
    let distance = Duration::from_nanos(nanoseconds.unsigned_abs());
    if nanoseconds < 0 {
        SystemTime::UNIX_EPOCH - distance
    } else {
        SystemTime::UNIX_EPOCH + distance
    }
}

/// Whether `name` is an .AAE file: not a photo, but the edits made to one.
fn is_edits(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("aae"))
}

/// What the files of one photo share: IMG_0001.HEIC, IMG_0001.AAE, and the IMG_E0001.HEIC
/// and IMG_O0001.AAE iOS adds once it is edited.
fn photo_key(folder: &str, name: &str) -> (String, String) {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = match stem.split_once('_') {
        Some((prefix, number)) => {
            let plain = number.strip_prefix(['E', 'O']).unwrap_or(number);
            format!("{prefix}_{plain}")
        }
        None => stem.to_owned(),
    };
    (folder.to_owned(), stem)
}

// MARK: - Local files

const PART_PREFIX: &str = ".compote-";
const PART_SUFFIX: &str = ".part";

/// A partial copy, removed when dropped (and gone by then if it was renamed).
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Removes the partial copies that killed pulls left in `directory`.
fn remove_stale_parts(directory: &Path) {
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

/// Where to copy `file` in `directory`; None when it is already there, with the same size.
/// A name held by another file (a different size, or a file of this pull, in `taken`, whose
/// name is the same to this computer) is left alone: the copy is numbered instead.
fn destination(
    directory: &Path,
    file: &MediaFile,
    taken: &mut HashSet<String>,
) -> Result<Option<PathBuf>> {
    let name = local_name(&file.name);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name.as_str(), String::new()),
    };
    let mut number = 1;
    loop {
        let path = directory.join(match number {
            1 => name.clone(),
            _ => format!("{stem} ({number}){extension}"),
        });
        number += 1;
        let key = path.to_string_lossy().to_lowercase();
        if taken.contains(&key) {
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(there) if there.is_file() && there.len() == file.size => {
                taken.insert(key);
                return Ok(None);
            }
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                taken.insert(key);
                return Ok(Some(path));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("looking at {}", path.display()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    /// The library of the fake device: path under /DCIM, days since 1970, content.
    type Library = Vec<(&'static str, u64, Vec<u8>)>;

    /// How the fake device misbehaves.
    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        /// Refuses to open this file.
        Refuses(&'static str),
        /// Drops the connection at the second read.
        HangsUp,
        /// Stops answering at the second read.
        Stalls,
        /// Files end after their first chunk.
        Truncates,
    }

    /// An AFC peer that serves `library`, panics on any request that isn't a read, and
    /// records the requests.
    async fn serve(
        mut stream: DuplexStream,
        library: Library,
        fault: Fault,
        seen: Arc<Mutex<Vec<(AfcOpcode, String)>>>,
    ) {
        let (mut open, mut reads) = (None::<(Vec<u8>, usize)>, 0);
        let mut header = [0u8; 40];
        while stream.read_exact(&mut header).await.is_ok() {
            let field = |i: usize| u64::from_le_bytes(header[i * 8..i * 8 + 8].try_into().unwrap());
            let mut argument = vec![0; field(1) as usize - header.len()];
            stream.read_exact(&mut argument).await.unwrap();
            let operation = AfcOpcode::try_from(field(4)).unwrap();
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let path = match operation {
                AfcOpcode::FileOpen => text(&argument[8..]),
                AfcOpcode::Read | AfcOpcode::FileClose => String::new(),
                _ => text(&argument),
            };
            seen.lock().unwrap().push((operation, path.clone()));
            let file = path
                .strip_prefix("/DCIM/")
                .and_then(|p| library.iter().find(|f| f.0 == p));
            let status = |code: u64| (AfcOpcode::Status, code.to_le_bytes().to_vec(), Vec::new());
            let data = |payload| (AfcOpcode::Data, Vec::new(), payload);
            let (answer, fields, payload) = match operation {
                AfcOpcode::ReadDir => {
                    let mut names = vec![".", ".."];
                    for (entry, ..) in &library {
                        let (folder, name) = entry.split_once('/').unwrap();
                        let name = match path.strip_prefix("/DCIM/") {
                            None => folder,
                            Some(wanted) if wanted == folder => name,
                            Some(_) => continue,
                        };
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                    data(names.join("\0").into_bytes())
                }
                AfcOpcode::GetFileInfo => match file {
                    Some((name, ..)) if name.ends_with("GONE.JPG") => status(8),
                    Some((_, days, content)) => data(
                        format!(
                            "st_size\0{}\0st_ifmt\0S_IFREG\0st_mtime\0{}\0",
                            content.len(),
                            days * DAY * 1_000_000_000
                        )
                        .into_bytes(),
                    ),
                    None => data(b"st_size\x0064\0st_ifmt\0S_IFDIR\0st_mtime\x000\0".to_vec()),
                },
                AfcOpcode::FileOpen => {
                    assert_eq!(argument[..8], 1u64.to_le_bytes(), "opened for writing");
                    if fault == Fault::Refuses(file.unwrap().0) {
                        status(10)
                    } else {
                        assert!(open.is_none(), "the previous file was left open");
                        open = Some((file.unwrap().2.clone(), 0));
                        (
                            AfcOpcode::FileOpenRes,
                            7u64.to_le_bytes().to_vec(),
                            Vec::new(),
                        )
                    }
                }
                AfcOpcode::Read => {
                    reads += 1;
                    match fault {
                        Fault::HangsUp if reads == 2 => return,
                        Fault::Stalls if reads == 2 => std::future::pending().await,
                        _ => {}
                    }
                    let (content, position) = open.as_mut().unwrap();
                    let asked = u64::from_le_bytes(argument[8..16].try_into().unwrap()) as usize;
                    let end = match fault {
                        Fault::Truncates => content.len().min(CHUNK as usize),
                        _ => content.len(),
                    };
                    let chunk = content[*position..end.min(*position + asked)].to_vec();
                    *position += chunk.len();
                    data(chunk)
                }
                AfcOpcode::FileClose => {
                    open = None;
                    status(0)
                }
                other => panic!("the photo library was asked for {other:?}"),
            };
            let fields_end = (header.len() + fields.len()) as u64;
            let mut packet = Vec::new();
            for field in [
                idevice::afc::MAGIC,
                fields_end + payload.len() as u64,
                fields_end,
                field(3),
                answer as u64,
            ] {
                packet.extend(field.to_le_bytes());
            }
            packet.extend(fields);
            packet.extend(payload);
            if stream.write_all(&packet).await.is_err() {
                return;
            }
        }
    }

    type Seen = Arc<Mutex<Vec<(AfcOpcode, String)>>>;

    fn photos(library: Library, fault: Fault) -> (Photos, Seen) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let seen = Seen::default();
        tokio::spawn(serve(theirs, library, fault, seen.clone()));
        let afc = AfcClient::new(idevice::Idevice::new(Box::new(ours), "test"));
        (Photos { afc }, seen)
    }

    fn library() -> Library {
        vec![
            ("100APPLE/IMG_0001.HEIC", 10, b"one".to_vec()),
            ("100APPLE/IMG_0001.MOV", 10, b"live".to_vec()),
            ("100APPLE/IMG_0002.JPG", 30, b"edited later".to_vec()),
            ("100APPLE/IMG_E0002.JPG", 31, b"edited".to_vec()),
            ("100APPLE/IMG_0002.AAE", 31, b"<plist/>".to_vec()),
            ("100APPLE/.hidden.JPG", 40, b"no".to_vec()),
            ("100APPLE/IMG_GONE.JPG", 40, b"no".to_vec()),
            ("101APPLE/IMG_0001.HEIC", 20, b"another one".to_vec()),
            ("101APPLE/IMG_0001.AAE", 20, b"<plist/>".to_vec()),
            (".MISC/Info.JPG", 40, b"no".to_vec()),
        ]
    }

    fn day(days: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(days * DAY)
    }

    fn paths(files: &[MediaFile]) -> Vec<String> {
        files.iter().map(MediaFile::path).collect()
    }

    fn file(name: &str, size: u64) -> MediaFile {
        MediaFile {
            folder: "100APPLE".into(),
            name: name.into(),
            size,
            modified: day(1),
        }
    }

    /// The files under `directory`, sorted, with their content.
    fn tree(directory: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        for folder in std::fs::read_dir(directory).unwrap().flatten() {
            for file in std::fs::read_dir(folder.path()).unwrap().flatten() {
                let name = format!(
                    "{}/{}",
                    folder.file_name().to_string_lossy(),
                    file.file_name().to_string_lossy()
                );
                files.push((name, std::fs::read(file.path()).unwrap()));
            }
        }
        files.sort();
        files
    }

    #[tokio::test]
    async fn lists_photos_and_videos_newest_first() {
        let (mut photos, seen) = photos(library(), Fault::None);
        let mut progress = Vec::new();
        let files = photos
            .list(Selection::default(), |done, total| {
                progress.push((done, total));
            })
            .await
            .unwrap();
        assert_eq!(
            paths(&files),
            [
                "100APPLE/IMG_E0002.JPG",
                "100APPLE/IMG_0002.JPG",
                "101APPLE/IMG_0001.HEIC",
                "100APPLE/IMG_0001.MOV",
                "100APPLE/IMG_0001.HEIC",
            ]
        );
        assert_eq!(files[2].size, 11);
        assert_eq!(files[2].modified, day(20));
        assert_eq!(progress.last(), Some(&(6, 6)));
        // Nothing is asked about files that can't be listed.
        let seen = seen.lock().unwrap();
        assert!(
            !seen
                .iter()
                .any(|(_, p)| p.contains("AAE") || p.contains("/."))
        );
    }

    #[tokio::test]
    async fn since_and_limit_select_the_newest() {
        for (since, limit, expected) in [
            (Some(20), None, 3),
            (Some(32), None, 0),
            (None, Some(1), 1),
            (Some(20), Some(2), 2),
            (None, Some(100), 5),
            (None, Some(0), 0),
        ] {
            let (mut photos, _) = photos(library(), Fault::None);
            let selection = Selection {
                since: since.map(day),
                limit,
            };
            let files = photos.list(selection, |_, _| {}).await.unwrap();
            assert_eq!(files.len(), expected, "{since:?} {limit:?}");
            if expected > 0 {
                assert_eq!(files[0].name, "IMG_E0002.JPG");
            }
        }
    }

    #[tokio::test]
    async fn the_edits_of_a_selected_photo_come_with_it() {
        let (mut photos, _) = photos(library(), Fault::None);
        let selection = Selection {
            since: None,
            limit: Some(1),
        };
        let files = photos.list_with_edits(selection, |_, _| {}).await.unwrap();
        assert_eq!(
            paths(&files),
            ["100APPLE/IMG_E0002.JPG", "100APPLE/IMG_0002.AAE"]
        );
    }

    #[tokio::test]
    async fn pull_copies_dates_and_content_then_skips() {
        let out = tempfile::tempdir().unwrap();
        // Several chunks, the last one partial.
        let video: Vec<u8> = (0..CHUNK * 2 + 5).map(|i| (i % 251) as u8).collect();
        let mut library = library();
        library.push(("101APPLE/IMG_0009.MOV", 50, video.clone()));
        library.push(("101APPLE/IMG_0010.JPG", 50, Vec::new()));
        let (mut photos, seen) = photos(library, Fault::None);
        let files = photos
            .list_with_edits(Selection::default(), |_, _| {})
            .await
            .unwrap();
        let mut copying = Vec::new();
        let pulled = photos
            .pull(&files, out.path(), |rank, file| {
                copying.push((rank, file.name.clone()));
            })
            .await
            .unwrap();
        assert_eq!((pulled.copied, pulled.skipped), (9, 0));
        assert_eq!(pulled.bytes, files.iter().map(|f| f.size).sum::<u64>());
        assert_eq!(copying[0], (1, "IMG_0010.JPG".to_owned()));

        let copied = tree(out.path());
        assert_eq!(copied.len(), 9, "{copied:?}");
        let content = |name: &str| &copied.iter().find(|f| f.0 == name).unwrap().1;
        assert_eq!(content("100APPLE/IMG_0001.HEIC"), b"one");
        assert_eq!(content("101APPLE/IMG_0001.HEIC"), b"another one");
        assert!(content("101APPLE/IMG_0009.MOV") == &video);
        let modified = std::fs::metadata(out.path().join("101APPLE/IMG_0009.MOV"))
            .and_then(|m| m.modified())
            .unwrap();
        assert_eq!(modified, day(50));

        // The second pull opens nothing on the device.
        seen.lock().unwrap().clear();
        let again = photos
            .pull(&files, out.path(), |_, file| {
                panic!("{file:?} copied again")
            })
            .await
            .unwrap();
        assert_eq!((again.copied, again.skipped), (0, 9));
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_interrupted_copy_leaves_no_file() {
        let big = || vec![("100APPLE/IMG_0001.MOV", 1, vec![1; CHUNK as usize * 3])];
        for fault in [Fault::HangsUp, Fault::Stalls, Fault::Truncates] {
            let out = tempfile::tempdir().unwrap();
            let (mut photos, _) = photos(big(), fault);
            let files = photos.list(Selection::default(), |_, _| {}).await.unwrap();
            let pull = photos.pull(&files, out.path(), |_, _| {});
            match fault {
                // Dropped halfway, as Ctrl-C does.
                Fault::Stalls => {
                    let wait = Duration::from_millis(300);
                    assert!(tokio::time::timeout(wait, pull).await.is_err());
                }
                Fault::HangsUp => {
                    let error = pull.await.unwrap_err().to_string();
                    assert!(error.contains("100APPLE/IMG_0001.MOV"), "{error}");
                }
                _ => {
                    let pulled = pull.await.unwrap();
                    assert_eq!(pulled.copied, 0);
                    assert!(pulled.failed[0].1.contains("size changed"));
                }
            }
            assert_eq!(tree(out.path()), []);
        }
    }

    #[tokio::test]
    async fn a_file_the_device_refuses_doesnt_stop_the_others() {
        let out = tempfile::tempdir().unwrap();
        let (mut photos, _) = photos(library(), Fault::Refuses("100APPLE/IMG_0002.JPG"));
        let files = photos.list(Selection::default(), |_, _| {}).await.unwrap();
        let pulled = photos.pull(&files, out.path(), |_, _| {}).await.unwrap();
        assert_eq!(pulled.copied, 4);
        assert_eq!(pulled.failed.len(), 1);
        assert_eq!(pulled.failed[0].0, "100APPLE/IMG_0002.JPG");
        assert_eq!(tree(out.path()).len(), 4);
    }

    #[tokio::test]
    async fn names_from_the_device_stay_in_the_directory() {
        let parent = tempfile::tempdir().unwrap();
        let out = parent.path().join("photos");
        let (mut photos, _) = photos(
            vec![
                ("100APPLE/../../evil.JPG", 1, b"a".to_vec()),
                ("100APPLE/..\\..\\evil.JPG", 1, b"bb".to_vec()),
                ("100APPLE/C:\\evil.JPG", 1, b"c".to_vec()),
                ("100APPLE/NUL.JPG", 1, b"d".to_vec()),
                ("100APPLE/a:b.JPG", 1, b"e".to_vec()),
            ],
            Fault::None,
        );
        // The first two start with a dot, which list leaves out: pull must hold by itself.
        let mut files = photos.list(Selection::default(), |_, _| {}).await.unwrap();
        files.push(file("../../evil.JPG", 1));
        files.push(file("..\\..\\evil.JPG", 2));
        let pulled = photos.pull(&files, &out, |_, _| {}).await.unwrap();
        assert_eq!(pulled.copied, 5);
        let names: Vec<_> = tree(&out).into_iter().map(|f| f.0).collect();
        assert_eq!(
            names,
            [
                "100APPLE/.._.._evil (2).JPG",
                "100APPLE/.._.._evil.JPG",
                "100APPLE/C__evil.JPG",
                "100APPLE/_NUL.JPG",
                "100APPLE/a_b.JPG",
            ]
        );
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 1);
    }

    #[test]
    fn local_names_are_valid_everywhere() {
        for (name, expected) in [
            ("IMG_0001.HEIC", "IMG_0001.HEIC"),
            ("été 1.JPG", "été 1.JPG"),
            (".", "_"),
            ("..", "__"),
            ("", "_"),
            ("/etc/passwd", "_etc_passwd"),
            ("a.JPG. ", "a.JPG__"),
            ("a\0\n.JPG", "a__.JPG"),
            ("con", "_con"),
            ("Aux.tar.gz", "_Aux.tar.gz"),
            ("NUL .JPG", "_NUL .JPG"),
            ("COM1.MOV", "_COM1.MOV"),
            ("lpt².MOV", "_lpt².MOV"),
            ("COM10.MOV", "COM10.MOV"),
            ("CONSOLE.MOV", "CONSOLE.MOV"),
        ] {
            assert_eq!(local_name(name), expected, "{name:?}");
        }
    }

    #[test]
    fn an_existing_file_of_another_size_is_kept() {
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join("IMG_0001.JPG"), b"mine").unwrap();
        let place = |size, taken: &mut HashSet<String>| {
            destination(out.path(), &file("IMG_0001.JPG", size), taken).unwrap()
        };
        assert_eq!(place(4, &mut HashSet::new()), None);
        let numbered = out.path().join("IMG_0001 (2).JPG");
        assert_eq!(place(7, &mut HashSet::new()), Some(numbered.clone()));
        // Once copied, it is recognized under that name.
        std::fs::write(numbered, b"another").unwrap();
        assert_eq!(place(7, &mut HashSet::new()), None);
        // Two files of one pull never share a copy, even with the same size.
        let mut taken = HashSet::new();
        assert_eq!(place(4, &mut taken), None);
        assert_eq!(
            place(4, &mut taken),
            Some(out.path().join("IMG_0001 (3).JPG"))
        );
    }

    #[test]
    fn only_old_partial_copies_are_removed() {
        let out = tempfile::tempdir().unwrap();
        for (name, old) in [
            (".compote-1.part", true),
            (".compote-2.part", false),
            ("IMG_0001.part", true),
        ] {
            let file = File::create(out.path().join(name)).unwrap();
            if old {
                file.set_modified(SystemTime::now() - STALE * 2).unwrap();
            }
        }
        remove_stale_parts(out.path());
        let exists = |name: &str| out.path().join(name).exists();
        assert!(!exists(".compote-1.part"));
        assert!(exists(".compote-2.part"));
        assert!(exists("IMG_0001.part"));
    }

    #[test]
    fn dates_before_1970_are_kept() {
        assert_eq!(
            time(-1_000_000_000),
            SystemTime::UNIX_EPOCH - Duration::from_secs(1)
        );
        assert_eq!(time(DAY as i64 * 1_000_000_000), day(1));
    }
}
