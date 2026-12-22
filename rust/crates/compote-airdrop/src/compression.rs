//! gzip and DVZip.

use std::io::{self, Write};

use flate2::{
    Compression as Level, Crc, Decompress, FlushDecompress, Status,
    write::{GzEncoder, ZlibEncoder},
};

use crate::Error;

/// How the body of an `/Upload` is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    /// One gzip member. For a receiver that does not announce DVZip.
    Gzip,
    /// Chunks after one another, each of a big-endian length of 4 bytes and either one zlib
    /// stream or, with the top bit of the length set, the bytes as they are.
    DvZip,
}

impl Compression {
    /// The `Content-Type` of the `/Upload`.
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Gzip => "application/x-cpio",
            Self::DvZip => "application/x-dvzip",
        }
    }

    pub fn from_content_type(value: &str) -> Option<Self> {
        let value = value.split(';').next().unwrap_or(value).trim();
        [Self::Gzip, Self::DvZip]
            .into_iter()
            .find(|c| c.content_type().eq_ignore_ascii_case(value))
    }
}

/// Senders cut the archive into pieces of 64 KiB. A chunk is not held in memory, so this only
/// refuses what no sender would send.
const MAX_CHUNK: u32 = 16 << 20;
const STORED: u32 = 1 << 31;
/// A gzip header holds a name and a comment. Real ones are a few tens of bytes.
const MAX_GZIP_HEADER: usize = 4096;

enum State {
    GzipHeader,
    GzipData,
    /// The sums after the data.
    GzipSums,
    /// After the only member: the rest is ignored.
    GzipEnd,
    ChunkLength,
    Stored(usize),
    Zlib(usize),
}

/// Decompresses what is given to it piece by piece, in blocks of bounded size.
pub struct Decoder {
    state: State,
    /// A header, a length or sums being read.
    head: Vec<u8>,
    inflate: Decompress,
    crc: Crc,
    block: Box<[u8]>,
}

impl Decoder {
    pub fn new(compression: Compression) -> Self {
        let (state, zlib) = match compression {
            Compression::Gzip => (State::GzipHeader, false),
            Compression::DvZip => (State::ChunkLength, true),
        };
        Self {
            state,
            head: Vec::new(),
            inflate: Decompress::new(zlib),
            crc: Crc::new(),
            block: vec![0; 32 << 10].into(),
        }
    }

    /// Whether everything read so far is whole and its sums were right.
    pub fn is_at_boundary(&self) -> bool {
        match self.state {
            State::GzipEnd => true,
            State::ChunkLength => self.head.is_empty(),
            _ => false,
        }
    }

    pub fn push(
        &mut self,
        mut input: &[u8],
        on: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while let Some((&first, rest)) = input.split_first() {
            match self.state {
                State::GzipHeader => {
                    self.head.push(first);
                    input = rest;
                    if is_gzip_header(&self.head)? {
                        self.head.clear();
                        self.state = State::GzipData;
                    } else if self.head.len() == MAX_GZIP_HEADER {
                        return Err(Error::Compressed("the gzip header is too long"));
                    }
                }
                State::GzipData => {
                    let (used, ended) = self.inflate(input, on)?;
                    input = &input[used..];
                    if ended {
                        self.state = State::GzipSums;
                    }
                }
                State::GzipSums => {
                    self.head.push(first);
                    input = rest;
                    if self.head.len() == 8 {
                        let sums = [self.crc.sum(), self.crc.amount()].map(u32::to_le_bytes);
                        if self.head != sums.concat() {
                            return Err(Error::Compressed("a sum is wrong"));
                        }
                        self.state = State::GzipEnd;
                    }
                }
                State::GzipEnd => return Ok(()),
                State::ChunkLength => {
                    self.head.push(first);
                    input = rest;
                    if let Ok(length) = <[u8; 4]>::try_from(self.head.as_slice()) {
                        self.head.clear();
                        self.state = chunk(u32::from_be_bytes(length))?;
                        self.inflate.reset(true);
                    }
                }
                State::Stored(left) => {
                    let (data, rest) = input.split_at(left.min(input.len()));
                    input = rest;
                    on(data)?;
                    self.state = match left - data.len() {
                        0 => State::ChunkLength,
                        left => State::Stored(left),
                    };
                }
                State::Zlib(left) => {
                    let (used, ended) = self.inflate(&input[..left.min(input.len())], on)?;
                    input = &input[used..];
                    self.state = match (left - used, ended) {
                        (0, true) => State::ChunkLength,
                        (left, false) if left > 0 => State::Zlib(left),
                        _ => return Err(Error::Compressed("a chunk is not one zlib stream")),
                    };
                }
            }
        }
        Ok(())
    }

    /// Decompresses all of `input`, or up to the end of the stream. How much was used, and
    /// whether the stream ended.
    fn inflate(
        &mut self,
        input: &[u8],
        on: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(usize, bool), Error> {
        let mut used = 0;
        loop {
            let (before_in, before_out) = (self.inflate.total_in(), self.inflate.total_out());
            let status = self
                .inflate
                .decompress(&input[used..], &mut self.block, FlushDecompress::None)
                .map_err(|_| Error::Compressed("not a deflate stream"))?;
            let read = (self.inflate.total_in() - before_in) as usize;
            let written = (self.inflate.total_out() - before_out) as usize;
            used += read;
            self.crc.update(&self.block[..written]);
            on(&self.block[..written])?;
            if status == Status::StreamEnd {
                return Ok((used, true));
            }
            if read == 0 && written == 0 {
                return match used == input.len() {
                    true => Ok((used, false)),
                    false => Err(Error::Compressed("not a deflate stream")),
                };
            }
        }
    }
}

fn chunk(length: u32) -> Result<State, Error> {
    match length & !STORED {
        0 => Err(Error::Compressed("a chunk is empty")),
        size if size > MAX_CHUNK => Err(Error::Compressed("a chunk is too long")),
        size if length & STORED != 0 => Ok(State::Stored(size as usize)),
        size => Ok(State::Zlib(size as usize)),
    }
}

/// Whether `head` is a whole gzip header (RFC 1952), given that no shorter part of it is.
fn is_gzip_header(head: &[u8]) -> Result<bool, Error> {
    const CRC: u8 = 2;
    const EXTRA: u8 = 4;
    const NAME: u8 = 8;
    const COMMENT: u8 = 16;
    let magic = &b"\x1f\x8b\x08"[..];
    if !head.starts_with(&magic[..head.len().min(3)]) {
        return Err(Error::Compressed("not gzip"));
    }
    let Some(flags) = head.get(3).filter(|_| head.len() >= 10) else {
        return Ok(false);
    };
    let mut len = 10;
    if flags & EXTRA != 0 {
        let Some(extra) = head.get(len..len + 2) else {
            return Ok(false);
        };
        len += 2 + usize::from(u16::from_le_bytes([extra[0], extra[1]]));
    }
    for field in [NAME, COMMENT] {
        if flags & field != 0 {
            let text = head.get(len..).unwrap_or_default();
            let Some(end) = text.iter().position(|byte| *byte == 0) else {
                return Ok(false);
            };
            len += end + 1;
        }
    }
    if flags & CRC != 0 {
        len += 2;
    }
    Ok(head.len() >= len)
}

/// What senders compress at a time.
const PIECE: usize = 64 << 10;

/// Compresses what is written to it.
pub enum Encoder<W: Write> {
    Gzip(GzEncoder<W>),
    DvZip { out: W, piece: Vec<u8> },
}

impl<W: Write> Encoder<W> {
    pub fn new(out: W, compression: Compression) -> Self {
        match compression {
            Compression::Gzip => Self::Gzip(GzEncoder::new(out, Level::default())),
            Compression::DvZip => Self::DvZip {
                out,
                piece: Vec::with_capacity(PIECE),
            },
        }
    }

    pub fn finish(self) -> io::Result<W> {
        match self {
            Self::Gzip(gzip) => gzip.finish(),
            Self::DvZip { mut out, piece } => {
                if !piece.is_empty() {
                    write_chunk(&mut out, &piece)?;
                }
                Ok(out)
            }
        }
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Gzip(gzip) => gzip.write(data),
            Self::DvZip { out, piece } => {
                if piece.len() == PIECE {
                    write_chunk(out, piece)?;
                    piece.clear();
                }
                let len = data.len().min(PIECE - piece.len());
                piece.extend_from_slice(&data[..len]);
                Ok(len)
            }
        }
    }

    /// Keeps the piece being filled: a flush does not change how the body is cut.
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Gzip(gzip) => gzip.flush(),
            Self::DvZip { out, .. } => out.flush(),
        }
    }
}

/// `piece` is at most 64 KiB. It is stored when compressing does not make it smaller.
fn write_chunk(out: &mut impl Write, piece: &[u8]) -> io::Result<()> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Level::default());
    zlib.write_all(piece)?;
    let zlib = zlib.finish()?;
    let (data, flag) = if zlib.len() < piece.len() {
        (zlib.as_slice(), 0)
    } else {
        (piece, STORED)
    };
    out.write_all(&(data.len() as u32 | flag).to_be_bytes())?;
    out.write_all(data)
}
