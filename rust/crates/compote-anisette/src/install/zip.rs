//! ZIP/ZIP64 directory discovery over HTTP ranges (swift-anisette's `RestoreArchive`).
//! Encrypted disk images are stored members and stay seekable; only the small
//! kernel member is inflated.

use crate::bytes::{slice, u16_at, u32_at, u64_at};
use crate::error::{Error, Result, bail, require};

use super::codec::inflated;
use super::file::AssetFile;

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    pub method: u16,
    pub compressed: u64,
    pub size: u64,
    pub offset: u64,
}

pub(crate) struct RestoreArchive {
    source: AssetFile,
    pub entries: Vec<Entry>,
}

struct Directory {
    count: u64,
    size: usize,
    offset: u64,
}

impl Directory {
    fn new(count: u64, size: u64, offset: u64) -> Result<Self> {
        require(
            count <= 100_000 && size <= 32 << 20,
            "ZIP directory exceeds limit",
        )?;
        Ok(Self {
            count,
            size: size as usize,
            offset,
        })
    }
}

enum End {
    Directory(Directory),
    Zip64 { locator: u64 },
}

impl RestoreArchive {
    pub fn open(source: AssetFile) -> Result<Self> {
        let tail = tail_offset(source.size)?;
        let directory = match end_record(&source.read(tail, (source.size - tail) as usize)?, tail)?
        {
            End::Directory(found) => found,
            End::Zip64 { locator } => {
                let record = zip64_record(&source.read(locator, 20)?)?;
                zip64(&source.read(record, 56)?)?
            }
        };
        let entries = parse(
            &source.read(directory.offset, directory.size)?,
            directory.count,
        )?;
        Ok(Self { source, entries })
    }

    /// A member pinned by its exact sizes. Stored members stay seekable and are not read here.
    pub fn member(&self, name: &str, compressed: u64, size: u64) -> Result<AssetFile> {
        let entry = find(name, &self.entries)?;
        require(
            entry.compressed == compressed
                && entry.size == size
                && entry.method == if compressed == size { 0 } else { 8 },
            &format!("Restore member {name} does not match pinned build"),
        )?;
        let header = self.source.read(entry.offset, header_size(entry)?)?;
        let file = self
            .source
            .section(data_offset(entry, &header)?, entry.compressed)?;
        if entry.method == 0 {
            return Ok(file);
        }
        let deflated = file.read(0, entry.compressed as usize)?;
        Ok(AssetFile::memory(inflated(&deflated, entry.size as usize)?))
    }
}

/// Start of the region holding the end record and its maximal comment.
fn tail_offset(size: u64) -> Result<u64> {
    require(size >= 22, "Truncated ZIP archive")?;
    Ok(size - size.min(65557))
}

fn end_record(tail: &[u8], tail_offset: u64) -> Result<End> {
    let mut found = None;
    for end in (0..=tail.len().saturating_sub(22)).rev() {
        if tail.len() < 22 {
            break;
        }
        if u32_at(tail, end)? == 0x0605_4b50
            && end + 22 + u16_at(tail, end + 20)? as usize == tail.len()
        {
            found = Some(end);
            break;
        }
    }
    let Some(end) = found else {
        bail!("ZIP end record missing")
    };
    require(u32_at(tail, end + 4)? == 0, "Multi-disk ZIP is unsupported")?;
    let count = u64::from(u16_at(tail, end + 10)?);
    let size = u64::from(u32_at(tail, end + 12)?);
    let offset = u64::from(u32_at(tail, end + 16)?);
    if count != 0xffff && size != 0xffff_ffff && offset != 0xffff_ffff {
        return Ok(End::Directory(Directory::new(count, size, offset)?));
    }
    let end_offset = tail_offset + end as u64;
    require(end_offset >= 20, "Missing ZIP64 locator")?;
    Ok(End::Zip64 {
        locator: end_offset - 20,
    })
}

fn zip64_record(locator: &[u8]) -> Result<u64> {
    require(
        u32_at(locator, 0)? == 0x0706_4b50 && u32_at(locator, 4)? == 0 && u32_at(locator, 16)? == 1,
        "Invalid ZIP64 locator",
    )?;
    u64_at(locator, 8)
}

fn zip64(record: &[u8]) -> Result<Directory> {
    require(
        u32_at(record, 0)? == 0x0606_4b50 && u64_at(record, 16)? == 0,
        "Invalid ZIP64 record",
    )?;
    Directory::new(
        u64_at(record, 32)?,
        u64_at(record, 40)?,
        u64_at(record, 48)?,
    )
}

fn parse(directory: &[u8], count: u64) -> Result<Vec<Entry>> {
    let mut position = 0;
    let mut entries = vec![];
    for _ in 0..count {
        require(
            u32_at(directory, position)? == 0x0201_4b50,
            "Invalid ZIP directory entry",
        )?;
        let flags = u16_at(directory, position + 8)?;
        require(flags & 1 == 0, "Encrypted ZIP members are unsupported")?;
        let name_length = u16_at(directory, position + 28)? as usize;
        let extra_length = u16_at(directory, position + 30)? as usize;
        let comment_length = u16_at(directory, position + 32)? as usize;
        let name =
            String::from_utf8_lossy(slice(directory, position + 46, name_length)?).into_owned();
        let mut compressed = u64::from(u32_at(directory, position + 20)?);
        let mut size = u64::from(u32_at(directory, position + 24)?);
        let mut local = u64::from(u32_at(directory, position + 42)?);
        let extra = slice(directory, position + 46 + name_length, extra_length)?;
        let mut cursor = 0;
        while cursor < extra.len() {
            let kind = u16_at(extra, cursor)?;
            let extra_size = u16_at(extra, cursor + 2)? as usize;
            let values = slice(extra, cursor + 4, extra_size)?;
            if kind == 1 {
                let mut at = 0;
                if size == 0xffff_ffff {
                    size = u64_at(values, at)?;
                    at += 8;
                }
                if compressed == 0xffff_ffff {
                    compressed = u64_at(values, at)?;
                    at += 8;
                }
                if local == 0xffff_ffff {
                    local = u64_at(values, at)?;
                }
            }
            cursor += 4 + extra_size;
        }
        entries.push(Entry {
            name,
            method: u16_at(directory, position + 10)?,
            compressed,
            size,
            offset: local,
        });
        position += 46 + name_length + extra_length + comment_length;
        require(position <= directory.len(), "Binary range exceeds buffer")?;
    }
    require(position == directory.len(), "Unexpected ZIP directory data")?;
    Ok(entries)
}

fn find<'a>(name: &str, entries: &'a [Entry]) -> Result<&'a Entry> {
    let mut matches = entries.iter().filter(|e| e.name == name);
    match (matches.next(), matches.next()) {
        (Some(entry), None) => Ok(entry),
        _ => Err(Error::new(format!(
            "Missing or duplicate ZIP member {name}"
        ))),
    }
}

/// The local header plus the member's expected name, which it must repeat. Checks the
/// encoding first, so only bounded deflated members are ever read whole.
fn header_size(entry: &Entry) -> Result<usize> {
    require(
        entry.method == 8 || (entry.method == 0 && entry.compressed == entry.size),
        "Unsupported ZIP member encoding",
    )?;
    require(
        entry.method == 0 || (entry.compressed <= 64 << 20 && entry.size <= 256 << 20),
        "Compressed ZIP member exceeds limit",
    )?;
    Ok(30 + entry.name.len())
}

fn data_offset(entry: &Entry, header: &[u8]) -> Result<u64> {
    let name = entry.name.as_bytes();
    require(
        u32_at(header, 0)? == 0x0403_4b50 && u16_at(header, 8)? == entry.method,
        "Invalid ZIP local header",
    )?;
    require(
        u16_at(header, 26)? as usize == name.len() && slice(header, 30, name.len())? == name,
        "ZIP local member name mismatch",
    )?;
    let extra = u16_at(header, 28)? as u64;
    entry
        .offset
        .checked_add(30 + name.len() as u64 + extra)
        .ok_or_else(|| Error::new("ZIP member offset overflow"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A ZIP of `(name, data, deflate)` members, ZIP64 when `zip64`.
    pub(crate) fn archive(members: &[(&str, &[u8], bool)], zip64: bool) -> Vec<u8> {
        let mut out = vec![];
        let mut directory = vec![];
        for (name, data, deflate) in members {
            let offset = out.len() as u64;
            let stored = if *deflate {
                miniz_oxide::deflate::compress_to_vec(data, 6)
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&(stored.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&[0xaa, 0xbb, 0, 0]);
            out.extend_from_slice(&stored);

            let mut extra = vec![];
            let (c, s, o) = if zip64 {
                extra.extend_from_slice(&1u16.to_le_bytes());
                extra.extend_from_slice(&24u16.to_le_bytes());
                extra.extend_from_slice(&(data.len() as u64).to_le_bytes());
                extra.extend_from_slice(&(stored.len() as u64).to_le_bytes());
                extra.extend_from_slice(&offset.to_le_bytes());
                (0xffff_ffffu32, 0xffff_ffffu32, 0xffff_ffffu32)
            } else {
                (stored.len() as u32, data.len() as u32, offset as u32)
            };
            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&[20, 3, 20, 0, 0, 0]);
            directory.extend_from_slice(&method.to_le_bytes());
            directory.extend_from_slice(&[0; 8]);
            directory.extend_from_slice(&c.to_le_bytes());
            directory.extend_from_slice(&s.to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0; 6]);
            directory.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
            directory.extend_from_slice(&o.to_le_bytes());
            directory.extend_from_slice(name.as_bytes());
            directory.extend_from_slice(&extra);
        }
        let directory_offset = out.len() as u64;
        out.extend_from_slice(&directory);
        let count = members.len() as u64;
        if zip64 {
            let record = out.len() as u64;
            out.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            out.extend_from_slice(&44u64.to_le_bytes());
            out.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&(directory.len() as u64).to_le_bytes());
            out.extend_from_slice(&directory_offset.to_le_bytes());
            out.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&record.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
        }
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        let short = if zip64 { 0xffff } else { count as u16 };
        out.extend_from_slice(&short.to_le_bytes());
        out.extend_from_slice(&short.to_le_bytes());
        let (size, offset) = if zip64 {
            (0xffff_ffffu32, 0xffff_ffffu32)
        } else {
            (directory.len() as u32, directory_offset as u32)
        };
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(b"end");
        out
    }

    #[test]
    fn reads_stored_and_deflated_members_from_the_central_directory() {
        let kernel = b"kernel kernel kernel kernel kernel".repeat(10);
        for zip64 in [false, true] {
            let data = archive(
                &[
                    ("image.dmg.aea", b"0123456789", false),
                    ("kernelcache", &kernel, true),
                ],
                zip64,
            );
            let archive = RestoreArchive::open(AssetFile::memory(data)).unwrap();
            assert_eq!(archive.entries.len(), 2);
            let image = archive.member("image.dmg.aea", 10, 10).unwrap();
            assert_eq!(image.read(3, 4).unwrap(), b"3456");
            let compressed = archive.entries[1].compressed;
            let member = archive
                .member("kernelcache", compressed, kernel.len() as u64)
                .unwrap();
            assert_eq!(member.read(0, kernel.len()).unwrap(), kernel);
            let error = archive.member("image.dmg.aea", 10, 11).err().unwrap();
            assert!(error.to_string().contains("does not match"), "{error}");
            assert!(archive.member("missing", 1, 1).is_err());
        }
    }

    #[test]
    fn rejects_a_file_without_an_end_record() {
        assert!(RestoreArchive::open(AssetFile::memory(vec![0; 100])).is_err());
        assert!(RestoreArchive::open(AssetFile::memory(vec![0; 10])).is_err());
    }
}
