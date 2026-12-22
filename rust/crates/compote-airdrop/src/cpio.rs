//! The odc cpio format (POSIX's "octet-oriented"): each entry is a header of 76 octal digits,
//! a name that ends with a NUL, and the data, with no padding.
//!
//! The newer format, `070701`, is refused: no AirDrop sender is known to use it.

use crate::Error;

const HEADER: usize = 76;
const MAGIC: &[u8] = b"070707";
/// With its NUL. No longer path is taken anyway.
const MAX_NAME: usize = 1025;
const END: &str = "TRAILER!!!";

/// What an entry can take besides its data.
pub const MAX_OVERHEAD: u64 = (HEADER + MAX_NAME) as u64;
/// The largest file it can hold: 11 octal digits.
pub const MAX_SIZE: u64 = 0o777_7777_7777;

const TYPE: u32 = 0o170000;
const DIRECTORY: u32 = 0o040000;
const FILE: u32 = 0o100000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    /// A link, a device, a pipe or a socket.
    Special,
}

#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
}

pub enum Event<'a> {
    /// An entry; its data follows, then `EntryEnd`.
    Entry(Entry),
    Data(&'a [u8]),
    EntryEnd,
}

/// Reads an archive given to it piece by piece.
#[derive(Default)]
pub struct Reader {
    /// The header and the name being read.
    head: Vec<u8>,
    /// The data still to come of the entry being read.
    data: Option<u64>,
    done: bool,
}

impl Reader {
    /// The end was read. What follows is padding.
    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn push(
        &mut self,
        mut input: &[u8],
        on: &mut impl FnMut(Event) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while !self.done {
            if let Some(left) = self.data {
                let len = input.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                let (data, rest) = input.split_at(len);
                input = rest;
                if !data.is_empty() {
                    on(Event::Data(data))?;
                }
                let left = left - len as u64;
                self.data = Some(left);
                if left > 0 {
                    return Ok(());
                }
                self.data = None;
                on(Event::EntryEnd)?;
            }
            let wanted = match self.head.get(..HEADER) {
                None => HEADER,
                Some(header) => HEADER + name_len(header)?,
            };
            let len = input.len().min(wanted - self.head.len());
            let (head, rest) = input.split_at(len);
            input = rest;
            self.head.extend_from_slice(head);
            if self.head.len() < wanted {
                return Ok(());
            }
            if wanted > HEADER {
                let entry = parse(&self.head)?;
                self.head.clear();
                if entry.name == END {
                    self.done = true;
                } else {
                    self.data = Some(entry.size);
                    on(Event::Entry(entry))?;
                }
            }
        }
        Ok(())
    }
}

fn octal(digits: &[u8]) -> Result<u64, Error> {
    digits.iter().try_fold(0, |n, digit| match digit {
        b'0'..=b'7' => Ok(n << 3 | u64::from(digit - b'0')),
        _ => Err(Error::Archive("a header is not octal")),
    })
}

fn name_len(header: &[u8]) -> Result<usize, Error> {
    if !header.starts_with(MAGIC) {
        return Err(Error::Archive("not an odc cpio"));
    }
    match octal(&header[59..65])? as usize {
        0 => Err(Error::Archive("an entry has no name")),
        len if len > MAX_NAME => Err(Error::Archive("a name is too long")),
        len => Ok(len),
    }
}

/// `head` is a whole header and its name.
fn parse(head: &[u8]) -> Result<Entry, Error> {
    let (header, name) = head.split_at(HEADER);
    let name = match name.split_last() {
        Some((0, name)) if !name.contains(&0) => name,
        _ => return Err(Error::Archive("a name does not end where it says")),
    };
    let links = octal(&header[36..42])?;
    Ok(Entry {
        name: std::str::from_utf8(name)
            .map_err(|_| Error::Archive("a name is not UTF-8"))?
            .to_owned(),
        size: octal(&header[65..76])?,
        kind: match octal(&header[18..24])? as u32 & TYPE {
            DIRECTORY => Kind::Directory,
            // The data of a file with several names may be with another of them.
            FILE if links <= 1 => Kind::File,
            _ => Kind::Special,
        },
    })
}

/// The header and name of an entry. `size` is at most [`MAX_SIZE`] and `name` at most
/// 1024 bytes.
pub fn header(name: &str, kind: Kind, inode: u32, modified: u64, size: u64) -> Vec<u8> {
    let (mode, links) = match kind {
        Kind::Directory => (DIRECTORY | 0o755, 2),
        _ => (FILE | 0o644, 1),
    };
    // The first user and the main group of a Mac. Unverified that a receiver does not care.
    let (user, group) = (501, 20);
    raw_header(
        name,
        [inode & 0o777777, mode, user, group, links],
        modified,
        size,
    )
}

pub fn end() -> Vec<u8> {
    raw_header(END, [0; 5], 0, 0)
}

fn raw_header(name: &str, fields: [u32; 5], modified: u64, size: u64) -> Vec<u8> {
    let [inode, mode, user, group, links] = fields;
    let modified = modified.min(MAX_SIZE);
    let name_len = name.len() + 1;
    format!(
        "070707000000{inode:06o}{mode:06o}{user:06o}{group:06o}{links:06o}000000\
         {modified:011o}{name_len:06o}{size:011o}{name}\0"
    )
    .into_bytes()
}
