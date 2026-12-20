//! The cpio archive a xip's pbzx stream decompresses to. Xcode's is the portable ASCII format
//! (odc, magic `070707`): a 76-byte header of octal fields, the NUL-terminated name, then the
//! data, with no padding.

use std::io::{self, Read};

use anyhow::{Context, Result, bail, ensure};

const ODC_MAGIC: &[u8; 6] = b"070707";
const HEADER_LEN: usize = 76;
const TRAILER: &str = "TRAILER!!!";

pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFLNK: u32 = 0o120000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub dev: u32,
    pub ino: u32,
    pub mode: u32,
    pub nlink: u32,
    pub mtime: u64,
    pub name: String,
    pub file_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Directory,
    File,
    Symlink,
    Other,
}

impl Header {
    pub fn kind(&self) -> Kind {
        match self.mode & S_IFMT {
            S_IFDIR => Kind::Directory,
            S_IFREG => Kind::File,
            S_IFLNK => Kind::Symlink,
            _ => Kind::Other,
        }
    }

    /// Unix permission bits.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn permissions(&self) -> u32 {
        self.mode & 0o7777
    }
}

fn octal(field: &[u8], what: &str) -> Result<u64> {
    let text = std::str::from_utf8(field).ok();
    text.and_then(|t| u64::from_str_radix(t, 8).ok())
        .with_context(|| format!("Bad cpio {what} field {:?}", String::from_utf8_lossy(field)))
}

/// Reads the entries of an odc cpio archive. After [`Archive::next_header`], the entry's data
/// is read with [`Archive::data`] or skipped by the next call.
pub struct Archive<R> {
    input: R,
    /// Bytes of the current entry's data not read yet.
    remaining: u64,
    finished: bool,
}

impl<R: Read> Archive<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            remaining: 0,
            finished: false,
        }
    }

    /// The next entry, or `None` after the trailer.
    pub fn next_header(&mut self) -> Result<Option<Header>> {
        if self.finished {
            return Ok(None);
        }
        if self.remaining > 0 {
            let skipped = io::copy(&mut (&mut self.input).take(self.remaining), &mut io::sink())?;
            ensure!(skipped == self.remaining, "Truncated cpio archive");
            self.remaining = 0;
        }
        let mut raw = [0u8; HEADER_LEN];
        self.input
            .read_exact(&mut raw)
            .context("Truncated cpio archive (no trailer)")?;
        if &raw[..6] != ODC_MAGIC {
            if &raw[..6] == b"070701" || &raw[..6] == b"070702" {
                bail!("cpio newc archives are not supported, only odc (070707)");
            }
            bail!("Bad cpio magic {:?}", String::from_utf8_lossy(&raw[..6]));
        }
        let field = |start: usize, len: usize, what: &str| octal(&raw[start..start + len], what);
        let dev = field(6, 6, "dev")? as u32;
        let ino = field(12, 6, "ino")? as u32;
        let mode = field(18, 6, "mode")? as u32;
        let nlink = field(36, 6, "nlink")? as u32;
        let mtime = field(48, 11, "mtime")?;
        let name_size = field(59, 6, "namesize")? as usize;
        let file_size = field(65, 11, "filesize")?;
        ensure!(name_size >= 1, "Empty cpio name");
        let mut name = vec![0u8; name_size];
        self.input
            .read_exact(&mut name)
            .context("Truncated cpio name")?;
        ensure!(name.pop() == Some(0), "cpio name is not NUL-terminated");
        let name = String::from_utf8(name).context("cpio name is not UTF-8")?;
        if name == TRAILER {
            self.finished = true;
            return Ok(None);
        }
        self.remaining = file_size;
        Ok(Some(Header {
            dev,
            ino,
            mode,
            nlink,
            mtime,
            name,
            file_size,
        }))
    }

    /// The current entry's data.
    pub fn data(&mut self) -> Data<'_, R> {
        Data { archive: self }
    }

    /// Reads the current entry's data whole, for symlink targets and small files.
    pub fn read_data(&mut self, limit: u64) -> Result<Vec<u8>> {
        ensure!(
            self.remaining <= limit,
            "cpio entry too large ({} bytes)",
            self.remaining
        );
        let mut out = Vec::with_capacity(self.remaining as usize);
        self.data().read_to_end(&mut out)?;
        ensure!(self.remaining == 0, "Truncated cpio entry");
        Ok(out)
    }
}

pub struct Data<'a, R> {
    archive: &'a mut Archive<R>,
}

impl<R: Read> Read for Data<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let archive = &mut *self.archive;
        if archive.remaining == 0 {
            return Ok(0);
        }
        let max = buf
            .len()
            .min(archive.remaining.min(usize::MAX as u64) as usize);
        let n = archive.input.read(&mut buf[..max])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Truncated cpio entry",
            ));
        }
        archive.remaining -= n as u64;
        Ok(n)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// Appends an odc entry.
    pub fn entry(out: &mut Vec<u8>, name: &str, mode: u32, ino: u32, nlink: u32, data: &[u8]) {
        out.extend_from_slice(
            format!(
                "070707{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:011o}{:06o}{:011o}",
                0,
                ino,
                mode,
                0,
                0,
                nlink,
                0,
                1_700_000_000u64,
                name.len() + 1,
                data.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(data);
    }

    pub fn trailer(out: &mut Vec<u8>) {
        entry(out, TRAILER, 0, 0, 1, b"");
    }

    #[test]
    fn reads_entries_and_skips_unread_data() {
        let mut a = Vec::new();
        entry(&mut a, ".", S_IFDIR | 0o755, 1, 2, b"");
        entry(&mut a, "./a.txt", S_IFREG | 0o644, 2, 1, b"hello");
        entry(&mut a, "./link", S_IFLNK | 0o755, 3, 1, b"a.txt");
        entry(&mut a, "./b", S_IFREG | 0o755, 4, 1, b"world!");
        trailer(&mut a);
        a.extend_from_slice(b"padding after the trailer");

        let mut archive = Archive::new(Cursor::new(a));
        let dot = archive.next_header().unwrap().unwrap();
        assert_eq!((dot.name.as_str(), dot.kind()), (".", Kind::Directory));
        let file = archive.next_header().unwrap().unwrap();
        assert_eq!(file.kind(), Kind::File);
        assert_eq!(file.permissions(), 0o644);
        assert_eq!(file.file_size, 5);
        assert_eq!(file.mtime, 1_700_000_000);
        // Not read: skipped by the next call.
        let link = archive.next_header().unwrap().unwrap();
        assert_eq!(link.kind(), Kind::Symlink);
        assert_eq!(archive.read_data(1024).unwrap(), b"a.txt");
        let b = archive.next_header().unwrap().unwrap();
        assert_eq!(b.ino, 4);
        let mut half = [0u8; 3];
        archive.data().read_exact(&mut half).unwrap();
        assert_eq!(&half, b"wor");
        assert!(archive.next_header().unwrap().is_none());
        assert!(archive.next_header().unwrap().is_none());
    }

    #[test]
    fn rejects_bad_input() {
        let mut a = Vec::new();
        entry(&mut a, "./a", S_IFREG | 0o644, 2, 1, b"hello");
        let mut truncated = Archive::new(Cursor::new(&a[..a.len() - 2]));
        truncated.next_header().unwrap();
        assert!(truncated.read_data(10).is_err());
        // No trailer.
        let mut archive = Archive::new(Cursor::new(&a));
        archive.next_header().unwrap();
        assert!(archive.next_header().is_err());
        let newc = b"070701".repeat(20);
        let error = Archive::new(Cursor::new(newc)).next_header().unwrap_err();
        assert!(error.to_string().contains("newc"), "{error}");
    }
}
