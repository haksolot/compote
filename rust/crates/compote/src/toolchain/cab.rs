//! Cabinet (`.cab`) files, read in one pass.
//!
//! The `cab` crate opens a new decompressor at the start of a folder for every file it reads,
//! which costs the square of a folder's size: swift.org's cabinets hold hundreds of files in
//! one LZX folder of hundreds of MB. This reader decompresses each folder once, in order, and
//! hands every wanted file its bytes as they come. Uncompressed, MSZIP and LZX folders are read
//! here; Quantum, which no cabinet compote reads uses, goes through the `cab` crate.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};

use anyhow::{Context, Result, bail};

const SIGNATURE: &[u8; 4] = b"MSCF";
const FLAG_RESERVE_PRESENT: u16 = 0x0004;
const CTYPE_NONE: u16 = 0;
const CTYPE_MSZIP: u16 = 1;
const CTYPE_LZX: u16 = 3;

/// A folder's decompressor.
enum Decoder {
    None,
    MsZip(MsZip),
    Lzx(Box<lzxd::Lzxd>),
}

/// MSZIP: each block is "CK" and a complete deflate stream whose window starts with the last
/// 32 KB of the blocks before it. The window is primed by inflating them as a stored block,
/// as the `cab` crate does, which needs nothing of flate2's backend beyond raw inflate.
struct MsZip {
    inflate: flate2::Decompress,
    window: Vec<u8>,
    out: Vec<u8>,
}

const MSZIP_WINDOW: usize = 32 * 1024;

impl MsZip {
    fn new() -> Self {
        Self {
            inflate: flate2::Decompress::new(false),
            window: Vec::with_capacity(MSZIP_WINDOW),
            out: Vec::new(),
        }
    }

    fn block(&mut self, data: &[u8], size: usize) -> io::Result<&[u8]> {
        let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
        let data = data
            .strip_prefix(b"CK")
            .ok_or_else(|| invalid("MSZIP block without its CK signature".into()))?;
        self.inflate.reset(false);
        if !self.window.is_empty() {
            let length = self.window.len() as u16;
            let mut stored = Vec::with_capacity(5 + self.window.len());
            stored.push(0);
            stored.extend_from_slice(&length.to_le_bytes());
            stored.extend_from_slice(&(!length).to_le_bytes());
            stored.extend_from_slice(&self.window);
            let mut primed = Vec::with_capacity(self.window.len());
            self.inflate
                .decompress_vec(&stored, &mut primed, flate2::FlushDecompress::Sync)
                .map_err(|e| invalid(format!("MSZIP: {e}")))?;
        }
        self.out.clear();
        self.out.reserve(size);
        self.inflate
            .decompress_vec(data, &mut self.out, flate2::FlushDecompress::Finish)
            .map_err(|e| invalid(format!("MSZIP: {e}")))?;
        if self.out.len() != size {
            return Err(invalid(format!(
                "MSZIP block of {} bytes, expected {size}",
                self.out.len()
            )));
        }
        if self.out.len() >= MSZIP_WINDOW {
            self.window.clear();
            self.window
                .extend_from_slice(&self.out[self.out.len() - MSZIP_WINDOW..]);
        } else {
            let total = self.window.len() + self.out.len();
            if total > MSZIP_WINDOW {
                self.window.drain(..total - MSZIP_WINDOW);
            }
            self.window.extend_from_slice(&self.out);
        }
        Ok(&self.out)
    }
}

/// A file of the cabinet: where it lies in its folder's uncompressed bytes.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub folder: usize,
    pub offset: u64,
    pub size: u64,
}

struct Folder {
    data_offset: u64,
    blocks: u16,
    compression: u16,
}

pub struct Cabinet<R> {
    reader: R,
    folders: Vec<Folder>,
    entries: Vec<Entry>,
    data_reserve: usize,
}

impl<R: Read + Seek> Cabinet<R> {
    pub fn new(mut reader: R) -> Result<Self> {
        let start = reader.stream_position()?;
        let mut header = [0u8; 36];
        reader
            .read_exact(&mut header)
            .context("Not a cabinet: too short")?;
        if &header[0..4] != SIGNATURE {
            bail!("Not a cabinet: no MSCF signature");
        }
        let files_offset = u32le(&header, 16) as u64;
        let folder_count = u16le(&header, 26) as usize;
        let file_count = u16le(&header, 28) as usize;
        let flags = u16le(&header, 30);
        let (mut folder_reserve, mut data_reserve) = (0usize, 0usize);
        if flags & FLAG_RESERVE_PRESENT != 0 {
            let mut reserve = [0u8; 4];
            reader.read_exact(&mut reserve)?;
            let header_reserve = u16le(&reserve, 0) as i64;
            folder_reserve = reserve[2] as usize;
            data_reserve = reserve[3] as usize;
            reader.seek(SeekFrom::Current(header_reserve))?;
        }
        if flags & 0x0003 != 0 {
            bail!("Cabinets spanning several files are not supported");
        }
        let mut folders = Vec::with_capacity(folder_count);
        for _ in 0..folder_count {
            let mut entry = [0u8; 8];
            reader.read_exact(&mut entry)?;
            folders.push(Folder {
                data_offset: u32le(&entry, 0) as u64,
                blocks: u16le(&entry, 4),
                compression: u16le(&entry, 6),
            });
            reader.seek(SeekFrom::Current(folder_reserve as i64))?;
        }
        reader.seek(SeekFrom::Start(start + files_offset))?;
        let mut entries = Vec::with_capacity(file_count);
        for _ in 0..file_count {
            let mut entry = [0u8; 16];
            reader.read_exact(&mut entry)?;
            let folder = u16le(&entry, 8) as usize;
            if folder >= folder_count {
                bail!("Cabinet file in folder {folder:#x}: continued files are not supported");
            }
            let mut name = Vec::new();
            loop {
                let mut byte = [0u8; 1];
                reader.read_exact(&mut byte)?;
                if byte[0] == 0 {
                    break;
                }
                name.push(byte[0]);
            }
            entries.push(Entry {
                name: String::from_utf8_lossy(&name).into_owned(),
                folder,
                offset: u32le(&entry, 4) as u64,
                size: u32le(&entry, 0) as u64,
            });
        }
        for folder in &mut folders {
            folder.data_offset += start;
        }
        Ok(Self {
            reader,
            folders,
            entries,
            data_reserve,
        })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Reads every file `open` returns a writer for, each folder once. `open` is called with
    /// each entry, in the cabinet's order; files it returns `None` for are skipped.
    pub fn extract<W: Write>(
        &mut self,
        mut open: impl FnMut(&Entry) -> Result<Option<W>>,
    ) -> Result<()> {
        let mut by_folder: HashMap<usize, Vec<(Entry, W)>> = HashMap::new();
        for entry in self.entries.clone() {
            if let Some(writer) = open(&entry)? {
                by_folder
                    .entry(entry.folder)
                    .or_default()
                    .push((entry, writer));
            }
        }
        let mut folders: Vec<_> = by_folder.into_iter().collect();
        folders.sort_by_key(|(index, _)| *index);
        for (index, mut files) in folders {
            files.sort_by_key(|(entry, _)| entry.offset);
            self.extract_folder(index, &mut files)
                .with_context(|| format!("Could not read folder {index} of the cabinet"))?;
        }
        Ok(())
    }

    fn extract_folder<W: Write>(&mut self, index: usize, files: &mut [(Entry, W)]) -> Result<()> {
        let folder = &self.folders[index];
        let compression = folder.compression & 0x000f;
        let mut decoder = match compression {
            CTYPE_NONE => Decoder::None,
            CTYPE_MSZIP => Decoder::MsZip(MsZip::new()),
            CTYPE_LZX => Decoder::Lzx(Box::new(lzxd::Lzxd::new(lzx_window(folder.compression)?))),
            _ => bail!(
                "compression {:#06x} is not read in one pass",
                folder.compression
            ),
        };
        let end = files
            .iter()
            .map(|(e, _)| e.offset + e.size)
            .max()
            .unwrap_or(0);
        self.reader.seek(SeekFrom::Start(folder.data_offset))?;
        // Uncompressed offset of the start of the current block.
        let mut position = 0u64;
        let mut next = 0usize;
        let mut compressed = Vec::new();
        for _ in 0..folder.blocks {
            if position >= end {
                break;
            }
            let mut header = [0u8; 8];
            self.reader.read_exact(&mut header)?;
            let compressed_size = u16le(&header, 4) as usize;
            let uncompressed_size = u16le(&header, 6) as usize;
            self.reader
                .seek(SeekFrom::Current(self.data_reserve as i64))?;
            compressed.resize(compressed_size, 0);
            self.reader.read_exact(&mut compressed)?;
            let block: &[u8] = match &mut decoder {
                Decoder::None => &compressed,
                Decoder::MsZip(mszip) => mszip.block(&compressed, uncompressed_size)?,
                Decoder::Lzx(lzx) => lzx
                    .decompress_next(&compressed, uncompressed_size)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?,
            };
            let block_end = position + block.len() as u64;
            // Hand each file the part of the block it covers.
            let mut i = next;
            while i < files.len() && files[i].0.offset < block_end {
                let (entry, writer) = &mut files[i];
                let from = entry.offset.max(position);
                let to = (entry.offset + entry.size).min(block_end);
                if from < to {
                    writer
                        .write_all(&block[(from - position) as usize..(to - position) as usize])?;
                }
                if entry.offset + entry.size <= block_end && i == next {
                    next += 1;
                }
                i += 1;
            }
            position = block_end;
        }
        if position < end {
            bail!("the folder ends at {position} bytes, before its files ({end})");
        }
        for (_, writer) in files.iter_mut() {
            writer.flush()?;
        }
        Ok(())
    }

    /// Whether `extract` reads every folder of this cabinet: uncompressed, MSZIP or LZX.
    pub fn one_pass(&self) -> bool {
        self.folders
            .iter()
            .all(|f| matches!(f.compression & 0x000f, CTYPE_NONE | CTYPE_MSZIP | CTYPE_LZX))
    }
}

fn lzx_window(compression: u16) -> Result<lzxd::WindowSize> {
    use lzxd::WindowSize::*;
    Ok(match (compression >> 8) & 0x1f {
        15 => KB32,
        16 => KB64,
        17 => KB128,
        18 => KB256,
        19 => KB512,
        20 => MB1,
        21 => MB2,
        22 => MB4,
        23 => MB8,
        24 => MB16,
        25 => MB32,
        window => bail!("Invalid LZX window {window}"),
    })
}

fn u16le(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32le(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Extracts the files `open` returns a writer for from the cabinet at `path`: in one pass
/// when its folders allow, through the `cab` crate otherwise.
pub fn extract_file<W: Write>(
    path: &std::path::Path,
    mut open: impl FnMut(&Entry) -> Result<Option<W>>,
) -> Result<()> {
    let file =
        std::fs::File::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    let mut cabinet = Cabinet::new(io::BufReader::new(file))
        .with_context(|| format!("Could not read {}", path.display()))?;
    if cabinet.one_pass() {
        return cabinet
            .extract(open)
            .with_context(|| format!("Could not extract {}", path.display()));
    }
    let entries = cabinet.entries().to_vec();
    let mut slow = cab::Cabinet::new(std::fs::File::open(path)?)
        .with_context(|| format!("Could not read {}", path.display()))?;
    for entry in &entries {
        if let Some(mut writer) = open(entry)? {
            let mut reader = slow.read_file(&entry.name)?;
            io::copy(&mut reader, &mut writer)?;
            writer.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A cabinet written by the `cab` crate: `None` or MSZIP compression.
    fn cabinet(compression: cab::CompressionType, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(compression);
        for (name, _) in files {
            folder.add_file(*name);
        }
        let mut writer = builder.build(Cursor::new(Vec::new())).unwrap();
        let mut i = 0;
        while let Some(mut file) = writer.next_file().unwrap() {
            file.write_all(files[i].1).unwrap();
            i += 1;
        }
        writer.finish().unwrap().into_inner()
    }

    fn extract_all(data: Vec<u8>, wanted: &[&str]) -> HashMap<String, Vec<u8>> {
        let mut cabinet = Cabinet::new(Cursor::new(data)).unwrap();
        let mut out: HashMap<String, Vec<u8>> = HashMap::new();
        let mut buffers: Vec<(String, std::rc::Rc<std::cell::RefCell<Vec<u8>>>)> = Vec::new();
        cabinet
            .extract(|entry| {
                if !wanted.contains(&entry.name.as_str()) {
                    return Ok(None);
                }
                let buffer = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                buffers.push((entry.name.clone(), buffer.clone()));
                Ok(Some(Shared(buffer)))
            })
            .unwrap();
        for (name, buffer) in buffers {
            out.insert(name, buffer.borrow().clone());
        }
        out
    }

    struct Shared(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn extracts_the_wanted_files_of_an_uncompressed_folder() {
        // Larger than a 32 KB block, so files straddle blocks.
        let big: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let data = cabinet(
            cab::CompressionType::None,
            &[("a", b"first"), ("b", &big), ("c", b"last"), ("d", b"")],
        );
        let files = extract_all(data, &["b", "c", "d"]);
        assert_eq!(files.len(), 3);
        assert_eq!(files["b"], big);
        assert_eq!(files["c"], b"last");
        assert_eq!(files["d"], b"");
    }

    #[test]
    fn lists_the_entries() {
        let data = cabinet(cab::CompressionType::None, &[("x", b"12"), ("y", b"345")]);
        let cabinet = Cabinet::new(Cursor::new(data)).unwrap();
        let names: Vec<_> = cabinet
            .entries()
            .iter()
            .map(|e| (e.name.as_str(), e.size))
            .collect();
        assert_eq!(names, [("x", 2), ("y", 3)]);
        assert!(cabinet.one_pass());
    }

    #[test]
    fn extracts_mszip_in_one_pass() {
        // Several 32 KB blocks, so that each block's window comes from the ones before.
        let big: Vec<u8> = (0..200_000u32).map(|i| ((i * 7) % 253) as u8).collect();
        let data = cabinet(
            cab::CompressionType::MsZip,
            &[("x", b"zipped"), ("big", &big), ("y", b"too")],
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.cab");
        std::fs::write(&path, &data).unwrap();
        assert!(Cabinet::new(Cursor::new(data)).unwrap().one_pass());
        extract_file(&path, |entry| {
            Ok(Some(std::fs::File::create(dir.path().join(&entry.name))?))
        })
        .unwrap();
        assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), b"zipped");
        assert_eq!(std::fs::read(dir.path().join("y")).unwrap(), b"too");
        assert_eq!(std::fs::read(dir.path().join("big")).unwrap(), big);
    }

    #[test]
    fn rejects_what_is_not_a_cabinet() {
        let error = Cabinet::new(Cursor::new(
            b"PK\x03\x04 this is a zip archive, not a cabinet at all".to_vec(),
        ))
        .err()
        .unwrap();
        assert!(error.to_string().contains("Not a cabinet"), "{error:#}");
    }

    /// LZX against Windows' own cabinets: `cargo test -p compote cab -- --ignored`, with
    /// swift.org's installer cache (`%LOCALAPPDATA%\Package Cache`) on this machine.
    #[test]
    #[ignore]
    fn reads_an_lzx_cabinet_like_the_cab_crate() {
        let Some(cache) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let cache = std::path::Path::new(&cache).join("Package Cache");
        let Some(path) = std::fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join("rtl.amd64.cab"))
            .find(|p| p.is_file())
        else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        extract_file(&path, |entry| {
            Ok(Some(std::fs::File::create(dir.path().join(&entry.name))?))
        })
        .unwrap();
        let mut slow = cab::Cabinet::new(std::fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = slow
            .folder_entries()
            .flat_map(|f| {
                f.file_entries()
                    .map(|e| e.name().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(!names.is_empty());
        for name in names {
            let mut expected = Vec::new();
            slow.read_file(&name)
                .unwrap()
                .read_to_end(&mut expected)
                .unwrap();
            assert_eq!(
                std::fs::read(dir.path().join(&name)).unwrap(),
                expected,
                "{name}"
            );
        }
    }
}
