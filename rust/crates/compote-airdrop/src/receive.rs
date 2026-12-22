//! Unpacks an upload, refusing whatever the user did not accept.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use tempfile::TempDir;

use crate::{
    AskFile, Compression, Error,
    compression::Decoder,
    cpio::{self, Entry, Event, Kind},
    names::{self, Platform},
};

/// What an upload may take. The sender announces sizes in the `/Ask`, but nothing binds it to
/// them: allow what the user accepted and the disk has room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Uncompressed, all files together.
    pub bytes: u64,
    /// What the archive holds, `.` and metadata included, and the folders made for what is in
    /// them. A folder that also has an entry of its own counts once, wherever that comes.
    pub entries: u32,
}

/// The body of an `/Upload`, unpacked as it arrives.
///
/// Files are written in a hidden directory inside the one given, and moved to their names by
/// [`finish`](Self::finish), all of them or none. An error, or dropping the upload, removes
/// them. If the process is killed, a directory `.compote-airdrop-*` stays.
pub struct Upload {
    /// `None` once the upload was refused.
    parts: Option<Parts>,
}

struct Parts {
    decoder: Decoder,
    archive: cpio::Reader,
    /// The bytes that may still come out of the decoder.
    left: u64,
    unpacker: Unpacker,
}

impl Upload {
    /// `files` are those of the `/Ask` the user accepted, `into` a directory that exists.
    pub fn new(
        into: &Path,
        files: &[AskFile],
        compression: Compression,
        limits: Limits,
    ) -> Result<Self, Error> {
        Self::on(Platform::HOST, into, files, compression, limits)
    }

    fn on(
        platform: Platform,
        into: &Path,
        files: &[AskFile],
        compression: Compression,
        limits: Limits,
    ) -> Result<Self, Error> {
        let listed = listed(files, platform)?;
        // No more entries than this are read, each being counted, plus the end.
        let overhead = (u64::from(limits.entries) + 2) * cpio::MAX_OVERHEAD;
        let parts = Parts {
            decoder: Decoder::new(compression),
            archive: cpio::Reader::default(),
            left: limits.bytes.saturating_add(overhead),
            unpacker: Unpacker {
                file: None,
                platform,
                listed,
                limits,
                seen: HashMap::new(),
                stage: tempfile::Builder::new()
                    .prefix(".compote-airdrop-")
                    .tempdir_in(into)?,
                into: into.to_owned(),
            },
        };
        Ok(Self { parts: Some(parts) })
    }

    /// Takes the next bytes of the body. True once the archive is whole: the body may have a
    /// few more bytes, which do not matter, or never be ended by the sender.
    pub fn write(&mut self, body: &[u8]) -> Result<bool, Error> {
        let parts = self.parts.as_mut().ok_or(Error::Refused)?;
        let result = parts.write(body);
        if result.is_err() {
            self.parts = None;
        }
        result
    }

    /// Moves what was received to its place, and returns where: the files and folders of the
    /// `/Ask`, in its order, without those that were not sent. One whose name is taken gets
    /// another, `photo (1).jpg`.
    pub fn finish(self) -> Result<Vec<PathBuf>, Error> {
        let parts = self.parts.ok_or(Error::Refused)?;
        if !parts.is_whole() {
            return Err(Error::Incomplete);
        }
        parts.unpacker.place()
    }
}

impl Parts {
    fn is_whole(&self) -> bool {
        self.archive.is_done() && self.decoder.is_at_boundary()
    }

    fn write(&mut self, body: &[u8]) -> Result<bool, Error> {
        let Self {
            decoder,
            archive,
            left,
            unpacker,
        } = self;
        decoder.push(body, &mut |block| {
            *left = left
                .checked_sub(block.len() as u64)
                .ok_or(Error::TooLarge)?;
            archive.push(block, &mut |event| unpacker.on(event))
        })?;
        Ok(self.is_whole())
    }
}

struct Unpacker {
    /// The file being written. Before `stage`, to be closed when that is removed.
    file: Option<File>,
    stage: TempDir,
    into: PathBuf,
    platform: Platform,
    listed: Vec<Listed>,
    /// What may still come.
    limits: Limits,
    /// Every path made in the stage, by what it is to the file system.
    seen: HashMap<String, Seen>,
}

struct Seen {
    path: String,
    /// A folder made for what is in it, whose own entry may still come.
    implied: bool,
}

impl Unpacker {
    fn on(&mut self, event: Event) -> Result<(), Error> {
        match event {
            Event::Entry(entry) => self.start(entry)?,
            Event::Data(data) => {
                if let Some(file) = &mut self.file {
                    file.write_all(data)?;
                }
            }
            Event::EntryEnd => self.file = None,
        }
        Ok(())
    }

    fn start(&mut self, entry: Entry) -> Result<(), Error> {
        let is_directory = entry.kind == Kind::Directory;
        if entry.kind == Kind::Special || is_directory && entry.size > 0 {
            return Err(Error::NotAFile(entry.name));
        }
        if is_directory && matches!(entry.name.as_str(), "." | "./") {
            return self.count();
        }
        let path = names::components(&entry.name, self.platform)?;
        if !self.covers(&path, is_directory) {
            return Err(Error::NotListed(entry.name));
        }
        // An implied folder was counted when it was made.
        let is_counted = is_directory
            && self
                .seen
                .get(&self.platform.fold(&path.join("/")))
                .is_some_and(|seen| seen.implied);
        if !is_counted {
            self.count()?;
        }
        self.limits.bytes = self
            .limits
            .bytes
            .checked_sub(entry.size)
            .ok_or(Error::TooLarge)?;
        if !is_directory && self.is_metadata(&path) {
            return Ok(());
        }
        for depth in 1..path.len() {
            self.make_directory(&path[..depth], true)?;
        }
        if is_directory {
            return self.make_directory(&path, false);
        }
        let place = self.stage.path().join(path.join("/"));
        if self.see(&path, false)? {
            return Err(Error::Duplicate(entry.name));
        }
        self.file = Some(File::create_new(place)?);
        Ok(())
    }

    fn count(&mut self) -> Result<(), Error> {
        self.limits.entries = self.limits.entries.checked_sub(1).ok_or(Error::TooLarge)?;
        Ok(())
    }

    /// Whether the user accepted this: a listed file, a listed folder and all that is in it,
    /// the folder around a listed file, or the metadata of one of them.
    fn covers(&self, path: &[String], is_directory: bool) -> bool {
        let is_listed = |path: &[String]| {
            self.listed.iter().any(|listed| {
                if listed.is_directory {
                    path.starts_with(&listed.path) && (is_directory || path.len() > 1)
                } else if is_directory {
                    listed.path.len() == 2 && path == &listed.path[..1]
                } else {
                    path == listed.path
                }
            })
        };
        let owner = || {
            let (name, folder) = path.split_last()?;
            let name = name.strip_prefix("._")?;
            Some([folder, &[name.to_owned()]].concat())
        };
        is_listed(path)
            || !is_directory
                && owner()
                    .is_some_and(|owner| self.listed.iter().any(|listed| listed.path == owner))
    }

    /// `._name` holds what a Mac knows of the file `name`. It is read and not kept, unless it
    /// is listed itself.
    fn is_metadata(&self, path: &[String]) -> bool {
        path.last().is_some_and(|name| name.starts_with("._"))
            && !self.listed.iter().any(|listed| listed.path == path)
    }

    /// Notes a path. True if it was there and only implied until now, or still is.
    fn see(&mut self, path: &[String], implied: bool) -> Result<bool, Error> {
        let path = path.join("/");
        match self.seen.entry(self.platform.fold(&path)) {
            std::collections::hash_map::Entry::Vacant(vacant) => {
                vacant.insert(Seen { path, implied });
                Ok(false)
            }
            std::collections::hash_map::Entry::Occupied(mut seen) => {
                let seen = seen.get_mut();
                if seen.path != path || !implied && !seen.implied {
                    return Err(Error::Duplicate(path));
                }
                seen.implied &= implied;
                Ok(true)
            }
        }
    }

    fn make_directory(&mut self, path: &[String], implied: bool) -> Result<(), Error> {
        if !self.see(path, implied)? {
            if implied {
                self.count()?;
            }
            fs::create_dir(self.stage.path().join(path.join("/")))?;
        }
        Ok(())
    }

    fn place(self) -> Result<Vec<PathBuf>, Error> {
        let mut placed = Vec::new();
        for listed in &self.listed {
            let path = listed.path.join("/");
            if !self.seen.contains_key(&self.platform.fold(&path)) {
                continue;
            }
            let from = self.stage.path().join(&path);
            match move_beside(&from, &self.into, listed) {
                Ok(to) => placed.push((to, listed.is_directory)),
                Err(error) => {
                    for (path, is_directory) in placed {
                        let _ = remove(&path, is_directory);
                    }
                    return Err(error.into());
                }
            }
        }
        Ok(placed.into_iter().map(|(path, _)| path).collect())
    }
}

/// Moves `from` into a directory of the same file system, under the first name of its own
/// that is free.
fn move_beside(from: &Path, into: &Path, listed: &Listed) -> io::Result<PathBuf> {
    let name = listed.path.last().map_or("", String::as_str);
    let mut number = 0;
    loop {
        let to = into.join(numbered(name, number));
        // Moving replaces what is there. A file's name is first taken by an empty file, so
        // that one made meanwhile by another program is not lost. For a folder, only an
        // empty one could be.
        let is_free = if listed.is_directory {
            fs::symlink_metadata(&to).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        } else {
            match OpenOptions::new().write(true).create_new(true).open(&to) {
                Ok(_) => true,
                // Windows says "access denied" of a name that a folder has.
                Err(_) if fs::symlink_metadata(&to).is_ok() => false,
                Err(e) => return Err(e),
            }
        };
        if is_free {
            return match fs::rename(from, &to) {
                Ok(()) => Ok(to),
                Err(error) => {
                    if !listed.is_directory {
                        let _ = remove(&to, false);
                    }
                    Err(error)
                }
            };
        }
        number += 1;
        if number == 10_000 {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
    }
}

fn remove(path: &Path, is_directory: bool) -> io::Result<()> {
    if is_directory {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// `photo.jpg`, then `photo (1).jpg`.
fn numbered(name: &str, number: u32) -> String {
    match name.rfind('.') {
        _ if number == 0 => name.to_owned(),
        Some(dot) if dot > 0 => format!("{} ({number}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({number})"),
    }
}

/// One file or directory of the accepted /Ask.
#[derive(Debug)]
pub struct Listed {
    pub path: Vec<String>,
    pub is_directory: bool,
}

/// Where the files of an /Ask will be in the archive: `./<name>`, or `./<folder>/<name>` for
/// a plain file.
pub fn listed(files: &[AskFile], platform: Platform) -> Result<Vec<Listed>, Error> {
    let mut seen = HashSet::new();
    let mut listed = Vec::new();
    for file in files {
        let path = names::components(&file.path, platform)?;
        let deepest = if file.is_directory { 1 } else { 2 };
        if !file.path.starts_with("./") || path.len() > deepest || path.last() != Some(&file.name) {
            return Err(Error::UnsafeName(file.path.clone()));
        }
        if !seen.insert(platform.fold(&path.join("/"))) {
            return Err(Error::Duplicate(file.path.clone()));
        }
        listed.push(Listed {
            path,
            is_directory: file.is_directory,
        });
    }
    // Something in a folder that is itself listed, or whose name a file has.
    if let Some(inside) = listed
        .iter()
        .find(|l| l.path.len() == 2 && seen.contains(&platform.fold(&l.path[0])))
    {
        return Err(Error::Duplicate(inside.path.join("/")));
    }
    Ok(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules of Windows, tested wherever this runs: these names are only refused there.
    fn on_windows(entries: &[(&str, Kind)]) -> Result<(), Error> {
        let into = tempfile::tempdir().unwrap();
        let trip = AskFile {
            name: "Trip".into(),
            file_type: "public.folder".into(),
            size: None,
            path: "./Trip".into(),
            is_directory: true,
        };
        let limits = Limits {
            bytes: 100,
            entries: 10,
        };
        let mut upload = Upload::on(
            Platform::Windows,
            into.path(),
            &[trip],
            Compression::DvZip,
            limits,
        )?;
        let mut archive = Vec::new();
        for (name, kind) in entries {
            archive.extend(cpio::header(name, *kind, 1, 0, 0));
        }
        archive.extend(cpio::end());
        let mut body = (archive.len() as u32 | 1 << 31).to_be_bytes().to_vec();
        body.extend(archive);
        let result = upload.write(&body).map(|_| ());
        if result.is_err() {
            assert_eq!(fs::read_dir(into.path()).unwrap().count(), 0);
        }
        result
    }

    #[test]
    fn windows_refuses_devices_and_streams() {
        assert!(on_windows(&[("./Trip/a.txt", Kind::File)]).is_ok());
        for name in ["NUL", "con.txt", "a.txt:stream", "a.", "a ", "COM1/x"] {
            let result = on_windows(&[
                ("./Trip/a.txt", Kind::File),
                (&format!("./Trip/{name}"), Kind::File),
            ]);
            assert!(matches!(result, Err(Error::UnsafeName(_))), "{name:?}");
        }
    }

    #[test]
    fn windows_refuses_names_that_differ_by_case() {
        for (first, second) in [
            ("./Trip/a.txt", "./Trip/A.TXT"),
            ("./Trip/été", "./Trip/ÉTÉ"),
            ("./Trip/a/1", "./Trip/A/2"),
        ] {
            let result = on_windows(&[(first, Kind::File), (second, Kind::File)]);
            assert!(matches!(result, Err(Error::Duplicate(_))), "{second:?}");
        }
        let folders = [("./Trip/a", Kind::Directory), ("./Trip/A", Kind::Directory)];
        assert!(matches!(on_windows(&folders), Err(Error::Duplicate(_))));
    }
}
