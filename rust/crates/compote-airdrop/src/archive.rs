//! Makes the body of an upload.

use std::{
    io::{self, Read, Write},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    Compression, Error,
    compression::Encoder,
    cpio::{self, Kind},
    names::{self, Platform},
};

/// Writes the body of an `/Upload` to `W` as it is made.
///
/// The entries are those of the `/Ask`, each at its [`path`](crate::AskFile::path), and what
/// is in its folders. After an error the body is worthless: it has no end, so the receiver
/// refuses it.
pub struct ArchiveWriter<W: Write> {
    out: Encoder<W>,
    inode: u32,
}

impl<W: Write> ArchiveWriter<W> {
    pub fn new(out: W, compression: Compression) -> Result<Self, Error> {
        let mut writer = Self {
            out: Encoder::new(out, compression),
            inode: 0,
        };
        writer.header(".", Kind::Directory, SystemTime::now(), 0)?;
        Ok(writer)
    }

    pub fn directory(&mut self, path: &str, modified: SystemTime) -> Result<(), Error> {
        names::components(path, Platform::Other)?;
        self.header(path, Kind::Directory, modified, 0)
    }

    /// Adds a file of exactly `size` bytes, at most 8 GiB less one: the format has no room
    /// for more.
    pub fn file(
        &mut self,
        path: &str,
        size: u64,
        modified: SystemTime,
        mut data: impl Read,
    ) -> Result<(), Error> {
        names::components(path, Platform::Other)?;
        if size > cpio::MAX_SIZE {
            return Err(Error::TooLarge);
        }
        self.header(path, Kind::File, modified, size)?;
        let copied = io::copy(&mut data.by_ref().take(size), &mut self.out)?;
        if copied < size || io::copy(&mut data.take(1), &mut io::sink())? > 0 {
            return Err(Error::Archive("a file changed while it was sent"));
        }
        Ok(())
    }

    /// Ends the archive and gives back what it was written to.
    pub fn finish(mut self) -> Result<W, Error> {
        self.out.write_all(&cpio::end())?;
        Ok(self.out.finish()?)
    }

    fn header(
        &mut self,
        path: &str,
        kind: Kind,
        modified: SystemTime,
        size: u64,
    ) -> Result<(), Error> {
        self.inode += 1;
        let modified = modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let header = cpio::header(path, kind, self.inode, modified, size);
        Ok(self.out.write_all(&header)?)
    }
}
