//! WAV files of 16-bit PCM, the only sound the prototype reads and writes.

use std::io::{self, Seek, SeekFrom, Write};

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

impl Format {
    pub fn bytes_per_frame(self) -> usize {
        usize::from(self.channels) * 2
    }
}

/// The format and the samples of the WAV file `bytes`.
pub fn parse(bytes: &[u8]) -> Result<(Format, &[u8])> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        bail!("not a WAV file");
    }
    let mut rest = &bytes[12..];
    let mut format = None;
    while rest.len() >= 8 {
        let length = u32::from_le_bytes(rest[4..8].try_into().expect("4 bytes")) as usize;
        // A file still being written may claim more than it has.
        let body = &rest[8..rest.len().min(8 + length)];
        match &rest[..4] {
            b"fmt " => {
                let at = |i: usize| -> Result<u16> {
                    let b = body.get(i..i + 2).context("its format is cut")?;
                    Ok(u16::from_le_bytes([b[0], b[1]]))
                };
                // 0xfffe names the encoding further on; with 16 bits it is PCM.
                if !matches!(at(0)?, 1 | 0xfffe) || at(14)? != 16 {
                    bail!("only 16-bit PCM is supported");
                }
                let read = Format {
                    rate: u32::from(at(4)?) | u32::from(at(6)?) << 16,
                    channels: at(2)?,
                };
                if !(8_000..=192_000).contains(&read.rate) || !(1..=2).contains(&read.channels) {
                    bail!("{} Hz with {} channels", read.rate, read.channels);
                }
                format = Some(read);
            }
            b"data" => {
                let format = format.context("it has no format")?;
                let whole = body.len() - body.len() % format.bytes_per_frame();
                return Ok((format, &body[..whole]));
            }
            _ => {}
        }
        // Chunks start at even offsets.
        rest = rest.get(8 + length + length % 2..).unwrap_or_default();
    }
    bail!("it has no sound")
}

/// Writes a WAV file as its samples come.
pub struct Writer<W: Write + Seek> {
    to: W,
    length: u32,
}

impl<W: Write + Seek> Writer<W> {
    pub fn new(mut to: W, format: Format) -> io::Result<Self> {
        let frame = format.bytes_per_frame() as u16;
        to.write_all(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0")?;
        to.write_all(&format.channels.to_le_bytes())?;
        to.write_all(&format.rate.to_le_bytes())?;
        to.write_all(&(format.rate * u32::from(frame)).to_le_bytes())?;
        to.write_all(&frame.to_le_bytes())?;
        to.write_all(b"\x10\0data\0\0\0\0")?;
        Ok(Self { to, length: 0 })
    }

    pub fn write(&mut self, samples: &[u8]) -> io::Result<()> {
        self.to.write_all(samples)?;
        self.length += samples.len() as u32;
        Ok(())
    }

    /// Fills in the lengths left empty at the start.
    pub fn finish(mut self) -> io::Result<()> {
        self.to.seek(SeekFrom::Start(4))?;
        self.to.write_all(&(self.length + 36).to_le_bytes())?;
        self.to.seek(SeekFrom::Start(40))?;
        self.to.write_all(&self.length.to_le_bytes())?;
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMAT: Format = Format {
        rate: 48_000,
        channels: 2,
    };

    fn file(samples: &[u8]) -> Vec<u8> {
        let mut to = io::Cursor::new(Vec::new());
        let mut writer = Writer::new(&mut to, FORMAT).unwrap();
        writer.write(samples).unwrap();
        writer.finish().unwrap();
        to.into_inner()
    }

    #[test]
    fn reads_what_it_writes() {
        assert_eq!(
            parse(&file(&[1, 2, 3, 4])).unwrap(),
            (FORMAT, &[1, 2, 3, 4][..])
        );
    }

    #[test]
    fn skips_other_chunks_and_a_cut_frame() {
        let mut bytes = file(&[1, 2, 3, 4, 5]);
        bytes.splice(12..12, *b"LIST\x03\0\0\0abc\0");
        assert_eq!(parse(&bytes).unwrap().1, [1, 2, 3, 4]);
    }

    #[test]
    fn refuses_what_it_cannot_play() {
        let mut float = file(&[0; 4]);
        float[20] = 3;
        for bytes in [&b"ID3"[..], &file(&[])[..36], &float] {
            assert!(parse(bytes).is_err());
        }
    }
}
