//! The code and the symbols of iOS's libraries, kept on this computer.
//!
//! lldb has no copy of these libraries, so it reads them from the app's memory: their headers,
//! their symbols, and the names of these in pieces of 512 bytes, over a hundred thousand
//! exchanges with the device. They are one file on iOS, the shared cache, mapped in every app
//! and never written: what was read once is right for every app and session until iOS is
//! updated. So the proxy answers these reads, in blocks read from the device the first time.
//!
//! Only the segments of code and symbols of the shared cache's libraries are, never data.
//! debugserver takes its own breakpoints out of what it reads.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use idevice::ReadWrite;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::packets::{self, Splitter};

/// What is read from the device at once: under debugserver's 128 KiB, even escaped.
const BLOCK: u64 = 1 << 16;
/// Blocks held in memory, 64 MiB.
const HELD: usize = 1024;
/// The length of a kept file past which nothing is added to it.
const MOST: u64 = 1 << 30;
/// How many files, each for one version of iOS on a model, are kept.
const FILES: usize = 3;
const EXTENSION: &str = "libraries";
const ANSWER: Duration = Duration::from_secs(30);
/// A library that every app has and that is always in the shared cache.
const IN_CACHE: &str = "/usr/lib/libSystem.B.dylib";

/// Reads `packet`'s memory, `x` or `m` with an address and a length.
fn request(packet: &[u8]) -> Option<(bool, Range<u64>)> {
    let (kind, rest) = packet.split_first()?;
    let (address, length) = std::str::from_utf8(rest).ok()?.split_once(',')?;
    let address = u64::from_str_radix(address, 16).ok()?;
    let length = u64::from_str_radix(length, 16).ok()?;
    let end = address.checked_add(length)?;
    (matches!(kind, b'x' | b'm') && length > 0).then_some((*kind == b'x', address..end))
}

/// A library in the app.
struct Image {
    /// How far from where it was linked it is.
    slide: u64,
    /// Its code and its symbols, as linked.
    segments: Vec<Range<u64>>,
}

#[derive(Default)]
pub struct Memory {
    /// Where to keep what is read, if anywhere.
    directory: Option<PathBuf>,
    images: Vec<Image>,
    /// The slide of the shared cache's libraries.
    slide: Option<u64>,
    /// The segments of these libraries, as linked, in order and joined.
    ranges: Vec<Range<u64>>,
    kept: Option<Kept>,
    asked: bool,
    /// Whether debugserver sends memory as it is, not in hexadecimal.
    pub binary: bool,
    /// By number, where each starts, as linked, and what it holds.
    blocks: HashMap<u64, (u64, Vec<u8>)>,
}

impl Memory {
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self {
            directory,
            ..Self::default()
        }
    }

    /// Learns where the libraries are from debugserver's answer to lldb, then asks it which
    /// shared cache this is. debugserver must have nothing else to answer.
    pub async fn learn(
        &mut self,
        answer: &[u8],
        server: &mut (impl ReadWrite + ?Sized),
        splitter: &mut Splitter,
    ) {
        if !self.add(&packets::unescape(answer)) || self.asked || self.directory.is_none() {
            return;
        }
        self.asked = true;
        let mut answers = Vec::new();
        let question = [b"jGetSharedCacheInfo:{}".to_vec()];
        if exchange(server, splitter, &question, &mut answers)
            .await
            .is_ok()
            && let Some(id) = shared_cache(&packets::unescape(&answers[0]))
            && let Some(directory) = &self.directory
        {
            match Kept::open(directory, &id) {
                Ok(kept) => {
                    if kept.index.is_empty() {
                        eprintln!(
                            "lldb reads iOS's libraries from the device. compote keeps them for the next times."
                        );
                    }
                    self.kept = Some(kept);
                }
                Err(error) => tracing::debug!("not keeping iOS's libraries: {error:#}"),
            }
        }
    }

    /// Whether the libraries of the JSON `answer` tell where the shared cache is.
    fn add(&mut self, answer: &[u8]) -> bool {
        let Ok(answer) = serde_json::from_slice::<Value>(answer) else {
            return false;
        };
        for image in answer["images"].as_array().into_iter().flatten() {
            let segments = || image["segments"].as_array().into_iter().flatten();
            let find = |name: &str| {
                let segment = segments().find(|s| s["name"] == name)?;
                let start = segment["vmaddr"].as_u64()?;
                Some(start..start.checked_add(segment["vmsize"].as_u64()?)?)
            };
            let (Some(loaded), Some(text)) = (image["load_address"].as_u64(), find("__TEXT"))
            else {
                continue;
            };
            let slide = loaded.wrapping_sub(text.start);
            if image["pathname"] == IN_CACHE && self.slide != Some(slide) {
                self.slide = Some(slide);
                self.blocks.clear();
            }
            self.images.push(Image {
                slide,
                segments: [Some(text), find("__LINKEDIT")]
                    .into_iter()
                    .flatten()
                    .collect(),
            });
        }
        // A library that isn't in the shared cache was linked at 0, so has another slide.
        let mut ranges: Vec<Range<u64>> = self
            .images
            .iter()
            .filter(|i| Some(i.slide) == self.slide)
            .flat_map(|i| i.segments.clone())
            .collect();
        ranges.sort_by_key(|r| r.start);
        self.ranges.clear();
        for range in ranges {
            match self.ranges.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => self.ranges.push(range),
            }
        }
        self.slide.is_some()
    }

    /// The answer to lldb's `packet` when it reads the libraries' code or symbols, from here or
    /// from the device. debugserver must have nothing else to answer.
    pub async fn answer(
        &mut self,
        packet: &[u8],
        server: &mut (impl ReadWrite + ?Sized),
        splitter: &mut Splitter,
    ) -> Option<Vec<u8>> {
        let (binary, wanted) = request(packet)?;
        // lldb only asks for x once it knows that debugserver has it.
        if binary && !self.binary {
            return None;
        }
        let slide = self.slide?;
        let wanted = wanted.start.checked_sub(slide)?..wanted.end.checked_sub(slide)?;
        let after = self.ranges.partition_point(|r| r.start <= wanted.start);
        let range = self.ranges[..after].last()?.clone();
        if wanted.end > range.end {
            return None;
        }

        let numbers = wanted.start / BLOCK..(wanted.end - 1) / BLOCK + 1;
        // Of each block, the part that is in the libraries.
        let part = |number: u64| {
            let start = (number * BLOCK).max(range.start);
            start..((number + 1) * BLOCK).min(range.end)
        };
        if self.blocks.len() + numbers.clone().count() > HELD {
            self.blocks.clear();
        }
        let mut missing = Vec::new();
        for number in numbers.clone() {
            let part = part(number);
            let whole = |(start, bytes): &(u64, Vec<u8>)| {
                *start <= part.start && start + bytes.len() as u64 >= part.end
            };
            if self.blocks.get(&number).is_some_and(whole) {
                continue;
            }
            match self.kept.as_mut().and_then(|k| k.get(number)).filter(whole) {
                Some(block) => {
                    self.blocks.insert(number, block);
                }
                None => missing.push((number, part)),
            }
        }
        if let Err(error) = self.fetch(&missing, slide, server, splitter).await {
            // lldb asks for less at once, and gets the device's own error.
            tracing::debug!("reading iOS's libraries: {error:#}");
            return None;
        }

        let mut bytes = Vec::with_capacity((wanted.end - wanted.start) as usize);
        for number in numbers {
            let (start, block) = &self.blocks[&number];
            let from = wanted.start.max(number * BLOCK) - start;
            let to = wanted.end.min((number + 1) * BLOCK) - start;
            bytes.extend_from_slice(&block[from as usize..to as usize]);
        }
        Some(packets::packet(&match binary {
            true => packets::escape(&bytes),
            false => crate::afc::hex(&bytes).into_bytes(),
        }))
    }

    async fn fetch(
        &mut self,
        missing: &[(u64, Range<u64>)],
        slide: u64,
        server: &mut (impl ReadWrite + ?Sized),
        splitter: &mut Splitter,
    ) -> Result<()> {
        if missing.is_empty() {
            return Ok(());
        }
        let kind = if self.binary { 'x' } else { 'm' };
        let questions: Vec<_> = missing
            .iter()
            .map(|(_, r)| format!("{kind}{:x},{:x}", r.start + slide, r.end - r.start).into_bytes())
            .collect();
        let mut answers = Vec::new();
        exchange(server, splitter, &questions, &mut answers).await?;
        for ((number, range), answer) in missing.iter().zip(answers) {
            let bytes = match self.binary {
                true => packets::unescape(&answer),
                false => unhex(&answer).unwrap_or_default(),
            };
            if bytes.len() as u64 != range.end - range.start {
                bail!(
                    "{} bytes instead of {}",
                    bytes.len(),
                    range.end - range.start
                );
            }
            if let Some(kept) = &mut self.kept
                && let Err(error) = kept.put(*number, range.start, &bytes)
            {
                tracing::debug!("not keeping iOS's libraries: {error:#}");
                self.kept = None;
            }
            self.blocks.insert(*number, (range.start, bytes));
        }
        Ok(())
    }
}

/// Sends every packet of `questions`, then reads as many answers.
async fn exchange(
    server: &mut (impl ReadWrite + ?Sized),
    splitter: &mut Splitter,
    questions: &[Vec<u8>],
    answers: &mut Vec<Vec<u8>>,
) -> Result<()> {
    let run = async {
        for question in questions {
            server.write_all(&packets::packet(question)).await?;
        }
        server.flush().await?;
        let mut buffer = vec![0; 1 << 16];
        while answers.len() < questions.len() {
            let read = server.read(&mut buffer).await?;
            if read == 0 {
                bail!("the device hung up");
            }
            let pieces = splitter.feed(&buffer[..read]);
            answers.extend(
                pieces
                    .iter()
                    .filter_map(|p| Some(packets::payload(p)?.to_vec())),
            );
        }
        anyhow::Ok(())
    };
    tokio::time::timeout(ANSWER, run)
        .await
        .context("no answer")?
}

/// The shared cache's identifier in debugserver's answer. It names a file.
fn shared_cache(answer: &[u8]) -> Option<String> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let id = answer["shared_cache_uuid"].as_str()?;
    let id = uuid::Uuid::parse_str(id).ok().filter(|id| !id.is_nil())?;
    // A cache of its own is not the system's.
    (answer["shared_cache_private_cache"] != true && answer["no_shared_cache"] != true)
        .then(|| id.to_string())
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(text).ok()?;
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Against a file cut short or damaged, not against anybody.
fn checksum(start: u64, bytes: &[u8]) -> u64 {
    let step = |sum: u64, word: u64| (sum ^ word).wrapping_mul(0x100_0000_01b3).rotate_left(23);
    let words = bytes.chunks(8).map(|chunk| {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        u64::from_le_bytes(word)
    });
    words.fold(step(0xcbf2_9ce4_8422_2325, start), step)
}

/// The blocks of one shared cache in a file: for each, one after the other, its start as
/// linked (8 bytes), its length (4), its checksum (8) and its bytes. The last of a block is the
/// right one.
struct Kept {
    file: File,
    length: u64,
    /// Where each block's record is, by number.
    index: HashMap<u64, u64>,
}

const HEADER: u64 = 20;

impl Kept {
    fn open(directory: &Path, id: &str) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        let path = directory.join(format!("{id}.{EXTENSION}"));
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        // One debugger at a time. The others read from the device.
        file.try_lock().context("in use")?;
        // The date tells which were used last.
        let _ = file.set_modified(std::time::SystemTime::now());
        prune(directory);

        let length = file.metadata()?.len();
        let (mut at, mut index) = (0, HashMap::new());
        let mut header = [0; HEADER as usize];
        while at + HEADER <= length {
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut header)?;
            let (start, size) = parse(&header);
            if size == 0 || size > BLOCK || at + HEADER + size > length {
                break;
            }
            index.insert(start / BLOCK, at);
            at += HEADER + size;
        }
        // What a compote closed while it wrote left.
        file.set_len(at)?;
        Ok(Self {
            file,
            length: at,
            index,
        })
    }

    fn get(&mut self, number: u64) -> Option<(u64, Vec<u8>)> {
        let at = *self.index.get(&number)?;
        let block = self.read(at);
        if block.is_none() {
            self.index.remove(&number);
        }
        block
    }

    fn read(&mut self, at: u64) -> Option<(u64, Vec<u8>)> {
        let mut header = [0; HEADER as usize];
        self.file.seek(SeekFrom::Start(at)).ok()?;
        self.file.read_exact(&mut header).ok()?;
        let (start, size) = parse(&header);
        let mut bytes = vec![0; size.min(BLOCK) as usize];
        self.file.read_exact(&mut bytes).ok()?;
        (checksum(start, &bytes).to_le_bytes() == header[12..]).then_some((start, bytes))
    }

    fn put(&mut self, number: u64, start: u64, bytes: &[u8]) -> Result<()> {
        if self.length >= MOST {
            return Ok(());
        }
        let mut record = Vec::with_capacity(bytes.len() + HEADER as usize);
        record.extend_from_slice(&start.to_le_bytes());
        record.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        record.extend_from_slice(&checksum(start, bytes).to_le_bytes());
        record.extend_from_slice(bytes);
        self.file.seek(SeekFrom::Start(self.length))?;
        self.file.write_all(&record)?;
        self.index.insert(number, self.length);
        self.length += record.len() as u64;
        Ok(())
    }
}

/// The start and the length of a block.
fn parse(header: &[u8; HEADER as usize]) -> (u64, u64) {
    let (start, rest) = header.split_at(8);
    let size = u32::from_le_bytes(rest[..4].try_into().unwrap_or_default());
    (
        u64::from_le_bytes(start.try_into().unwrap_or_default()),
        size.into(),
    )
}

/// Removes the files of the versions of iOS used the longest ago.
fn prune(directory: &Path) {
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == EXTENSION))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    for (_, path) in files.into_iter().skip(FILES) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: u64 = 0x40_0000;
    const START: u64 = 0x1_8000_0000;
    const ID: &str = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0";

    /// The byte at an address, as linked.
    fn byte(address: u64) -> u8 {
        (address ^ (address >> 8) ^ (address >> 16)) as u8
    }

    fn images() -> Vec<u8> {
        let image = |path: &str, loaded: u64, text: u64, symbols: u64| {
            serde_json::json!({
                "pathname": path, "load_address": loaded,
                "segments": [
                    { "name": "__TEXT", "vmaddr": text, "vmsize": 0x1_8000 },
                    { "name": "__DATA", "vmaddr": text + 0x10_0000, "vmsize": 0x4000 },
                    { "name": "__LINKEDIT", "vmaddr": symbols, "vmsize": 0x8000 },
                ],
            })
        };
        let symbols = START + 0x100_0000;
        let json = serde_json::json!({ "images": [
            image("/usr/lib/libobjc.A.dylib", START + SLIDE, START, symbols),
            image(IN_CACHE, START + 0x1_8000 + SLIDE, START + 0x1_8000, symbols),
            image("/private/var/App.app/Kit", 0x1_0500_0000, 0, 0x1_8000),
        ]});
        packets::escape(json.to_string().as_bytes())
    }

    /// A debugserver that reads memory, and the packets it got.
    fn device(
        id: &'static str,
        binary: bool,
    ) -> (
        tokio::io::DuplexStream,
        tokio::task::JoinHandle<Vec<String>>,
    ) {
        let (ours, mut theirs) = tokio::io::duplex(1 << 12);
        let served = tokio::spawn(async move {
            let (mut seen, mut splitter) = (Vec::new(), Splitter::default());
            let mut buffer = [0; 4096];
            loop {
                let read = theirs.read(&mut buffer).await.unwrap_or(0);
                if read == 0 {
                    return seen;
                }
                for piece in splitter.feed(&buffer[..read]) {
                    let packet = packets::payload(&piece).unwrap();
                    let answer = match request(packet) {
                        Some((as_is, range)) => {
                            assert_eq!(as_is, binary);
                            let range = range.start - SLIDE..range.end - SLIDE;
                            let bytes: Vec<u8> = range.map(byte).collect();
                            match binary {
                                true => packets::escape(&bytes),
                                false => crate::afc::hex(&bytes).into_bytes(),
                            }
                        }
                        None => {
                            let info = serde_json::json!({ "shared_cache_uuid": id });
                            packets::escape(info.to_string().as_bytes())
                        }
                    };
                    seen.push(String::from_utf8_lossy(packet).into_owned());
                    let _ = theirs.write_all(&packets::packet(&answer)).await;
                }
            }
        });
        (ours, served)
    }

    /// One session that makes `reads`, as linked: the bytes, and how many reads the device got.
    async fn session(directory: Option<&Path>, binary: bool, reads: &[(u64, u64)]) -> usize {
        let (mut server, served) = device(ID, binary);
        let mut splitter = Splitter::default();
        let mut memory = Memory::new(directory.map(Path::to_owned));
        memory.binary = binary;
        memory.learn(&images(), &mut server, &mut splitter).await;
        for &(start, length) in reads {
            let kind = if binary { 'x' } else { 'm' };
            let packet = format!("{kind}{:x},{length:x}", start + SLIDE);
            let answer = memory.answer(packet.as_bytes(), &mut server, &mut splitter);
            let answer = answer.await.expect(&packet);
            let payload = packets::payload(&answer).unwrap();
            let bytes = match binary {
                true => packets::unescape(payload),
                false => unhex(payload).unwrap(),
            };
            let expected: Vec<u8> = (start..start + length).map(byte).collect();
            assert!(bytes == expected, "{packet}");
        }
        drop(server);
        let seen = served.await.unwrap();
        seen.iter().filter(|p| !p.starts_with('j')).count()
    }

    #[tokio::test]
    async fn reads_a_block_once_and_keeps_it_for_the_next_session() {
        let directory = tempfile::tempdir().unwrap();
        // In a block, over two, at both ends of a segment, and the whole of the two joined.
        let reads = [
            (START + 0x100, 0x200),
            (START + 0x300, 0x200),
            (START + 0xff00, 0x200),
            (START + 0x100_7f00, 0x100),
            (START, 0x3_0000),
        ];
        for binary in [true, false] {
            assert_eq!(session(None, binary, &reads).await, 4);
        }
        assert_eq!(session(Some(directory.path()), true, &reads).await, 4);
        assert_eq!(session(Some(directory.path()), true, &reads).await, 0);
        assert_eq!(session(Some(directory.path()), false, &reads).await, 0);

        // Cut short in its last block, then damaged in its first.
        let path = directory.path().join(format!("{ID}.{EXTENSION}"));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.pop();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(session(Some(directory.path()), true, &reads).await, 1);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[1000] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(session(Some(directory.path()), true, &reads).await, 1);
        assert_eq!(session(Some(directory.path()), true, &reads).await, 0);
    }

    #[tokio::test]
    async fn leaves_the_rest_to_debugserver() {
        let (mut server, _served) = device(ID, true);
        let mut splitter = Splitter::default();
        let mut memory = Memory::new(None);
        memory.binary = true;
        let inside = format!("x{:x},10", START + SLIDE);
        let mut answer = async |memory: &mut Memory, packet: &str| {
            let answer = memory.answer(packet.as_bytes(), &mut server, &mut splitter);
            answer.await.is_some()
        };
        // Before it knows where the libraries are.
        assert!(!answer(&mut memory, &inside).await);
        assert!(memory.add(&packets::unescape(&images())));
        assert!(answer(&mut memory, &inside).await);
        for (address, length) in [
            (START + 0x10_0000, 0x10),     // data
            (START + 0x2_ff00, 0x200),     // past the code
            (START - 0x100, 0x200),        // before it
            (0x1_0500_0000 - SLIDE, 0x10), // the app's own library
        ] {
            let packet = format!("x{:x},{length:x}", address + SLIDE);
            assert!(!answer(&mut memory, &packet).await, "{packet}");
        }
        for packet in ["x0,0", "qC", "xffffffffffffffff,10", "m,", ""] {
            assert!(!answer(&mut memory, packet).await, "{packet}");
        }
        memory.binary = false;
        assert!(!answer(&mut memory, &inside).await);
    }

    #[test]
    fn keeps_one_file_for_each_of_the_last_versions_of_ios() {
        let id = |text: &str| shared_cache(text.as_bytes());
        assert_eq!(
            id(&format!(
                r#"{{"shared_cache_uuid":"{}"}}"#,
                ID.to_uppercase()
            ))
            .as_deref(),
            Some(ID)
        );
        assert_eq!(id(r#"{"shared_cache_uuid":"../../x"}"#), None);
        assert_eq!(
            id(&format!(r#"{{"shared_cache_uuid":"{}"}}"#, "0".repeat(32))),
            None
        );
        assert_eq!(id("OK"), None);

        let directory = tempfile::tempdir().unwrap();
        let first = Kept::open(directory.path(), "0").unwrap();
        // Another debugger has it.
        assert!(Kept::open(directory.path(), "0").is_err());
        drop(first);
        for id in ["1", "2", "3"] {
            std::thread::sleep(Duration::from_millis(20));
            Kept::open(directory.path(), id).unwrap();
        }
        let files = std::fs::read_dir(directory.path()).unwrap();
        let mut names: Vec<_> = files.map(|f| f.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["1.libraries", "2.libraries", "3.libraries"]);
    }
}
