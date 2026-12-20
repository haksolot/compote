//! LZBITMAP, decmpfs method 14: the decoder of libzbitmap
//! (Copyright (c) 2022 Corellium LLC, MIT, by Ernesto A. Fernández), which
//! swift-anisette links, translated to Rust.
//!
//! A stream is `ZBM\x09` then chunks, each `u24 length, u24 decoded length` and
//! either the bytes themselves or a compressed body; a chunk decoding to nothing ends it.

use crate::error::{Error, Result, require};

const MAX_CHUNK: usize = 0x8000;
const BITMAP_COUNT: usize = 12;
const BITMAP_BYTES: usize = 17;

#[derive(Clone, Copy, Default)]
struct Bitmap {
    bitmap: u8,
    period_bytes: u8,
}

fn invalid() -> Error {
    Error::new("Invalid LZBITMAP data")
}

fn u24(data: &[u8], at: usize) -> usize {
    usize::from(data[at]) | usize::from(data[at + 1]) << 8 | usize::from(data[at + 2]) << 16
}

/// Decodes `source`, whose output may not exceed `maximum` bytes.
pub(crate) fn decode(source: &[u8], maximum: usize) -> Result<Vec<u8>> {
    require(
        maximum > 0 && maximum <= 64 << 20,
        "Invalid LZBITMAP output limit",
    )?;
    require(source.starts_with(b"ZBM\x09"), "Invalid LZBITMAP data")?;
    let mut output = Vec::with_capacity(maximum);
    let mut rest = &source[4..];
    loop {
        require(rest.len() >= 6, "Invalid LZBITMAP data")?;
        let length = u24(rest, 0);
        require(length >= 6 && length <= rest.len(), "Invalid LZBITMAP data")?;
        let decoded = u24(rest, 3);
        require(decoded <= MAX_CHUNK, "Invalid LZBITMAP data")?;
        require(
            decoded <= maximum - output.len(),
            "LZBITMAP data exceeds its output limit",
        )?;
        let chunk = &rest[..length];
        if length == decoded + 6 {
            output.extend_from_slice(&chunk[6..]);
        } else {
            Chunk::new(chunk, decoded, output.len())?.decode(&mut output)?;
        }
        rest = &rest[length..];
        if decoded == 0 {
            return Ok(output);
        }
    }
}

/// One compressed chunk: literal bytes from the start, periods in the first metadata
/// area, bitmaps in the second, bitmap numbers as nibbles in the third, and the twelve
/// most common bitmaps packed in its last 17 bytes.
struct Chunk<'a> {
    source: &'a [u8],
    decoded: usize,
    previous: usize,
    written: usize,
    period: usize,
    data: usize,
    meta_1: usize,
    meta_2: usize,
    meta_3: usize,
    nibble: bool,
    bitmaps: [Bitmap; BITMAP_COUNT],
}

impl<'a> Chunk<'a> {
    fn new(source: &'a [u8], decoded: usize, previous: usize) -> Result<Self> {
        require(source.len() >= 15, "Invalid LZBITMAP data")?;
        let offsets = [u24(source, 6), u24(source, 9), u24(source, 12)];
        require(
            offsets.iter().all(|&o| o < source.len()),
            "Invalid LZBITMAP data",
        )?;
        require(source.len() >= BITMAP_BYTES, "Invalid LZBITMAP data")?;
        let mut bitmaps = [Bitmap::default(); BITMAP_COUNT];
        let packed = &source[source.len() - BITMAP_BYTES..];
        let bit = |index: usize| (packed[index / 8] >> (index % 8)) & 1;
        for (number, bitmap) in bitmaps.iter_mut().enumerate() {
            let base = number * 10;
            bitmap.bitmap = (0..8).fold(0, |value, i| value | bit(base + i) << i);
            bitmap.period_bytes = bit(base + 8) | bit(base + 9) << 1;
            require(bitmap.period_bytes <= 2, "Invalid LZBITMAP data")?;
        }
        Ok(Self {
            source,
            decoded,
            previous,
            written: 0,
            period: 8,
            data: 15,
            meta_1: offsets[0],
            meta_2: offsets[1],
            meta_3: offsets[2],
            nibble: false,
            bitmaps,
        })
    }

    fn decode(mut self, output: &mut Vec<u8>) -> Result<()> {
        while self.written < self.decoded {
            let number = self.read_nibble()?;
            let repeat = self.repetition()?;
            for _ in 0..repeat {
                self.apply_number(number, output)?;
            }
        }
        Ok(())
    }

    fn read_nibble(&mut self) -> Result<u8> {
        let byte = *self.source.get(self.meta_3).ok_or_else(invalid)?;
        if self.nibble {
            self.nibble = false;
            self.meta_3 += 1;
            Ok(byte >> 4)
        } else {
            self.nibble = true;
            Ok(byte & 0xf)
        }
    }

    fn rewind_nibble(&mut self) {
        if self.nibble {
            self.nibble = false;
        } else {
            self.nibble = true;
            self.meta_3 -= 1;
        }
    }

    /// How many times the bitmap number just read applies.
    fn repetition(&mut self) -> Result<u16> {
        // Don't confuse the trailing bitmaps with a repetition count.
        if self.decoded - self.written <= 8 {
            return Ok(1);
        }
        let mut nibble = self.read_nibble()?;
        if nibble != 0xf {
            self.rewind_nibble();
            return Ok(1);
        }
        // Repeating a number three times would save nothing, so counts start at 4.
        let mut total: u16 = 4;
        while nibble == 0xf {
            nibble = self.read_nibble()?;
            total = total.checked_add(u16::from(nibble)).ok_or_else(invalid)?;
        }
        Ok(total)
    }

    fn apply_number(&mut self, number: u8, output: &mut Vec<u8>) -> Result<()> {
        match number {
            0xf => Err(invalid()),
            3.. => self.apply(self.bitmaps[usize::from(number) - 3], output),
            _ => {
                let bitmap = *self.source.get(self.meta_2).ok_or_else(invalid)?;
                self.meta_2 += 1;
                self.apply(
                    Bitmap {
                        bitmap,
                        period_bytes: number,
                    },
                    output,
                )
            }
        }
    }

    fn apply(&mut self, bitmap: Bitmap, output: &mut Vec<u8>) -> Result<()> {
        if bitmap.period_bytes > 0 {
            let mut period: u16 = 0;
            for i in 0..bitmap.period_bytes {
                let byte = *self.source.get(self.meta_1).ok_or_else(invalid)?;
                period |= u16::from(byte) << (i * 8);
                self.meta_1 += 1;
            }
            self.period = usize::from(period);
        }
        require(self.period != 0, "Invalid LZBITMAP data")?;
        for i in 0..8 {
            if self.written == self.decoded {
                break;
            }
            if bitmap.bitmap & 1 << i != 0 {
                let byte = *self.source.get(self.data).ok_or_else(invalid)?;
                output.push(byte);
                self.data += 1;
            } else {
                require(
                    self.previous + self.written >= self.period,
                    "Invalid LZBITMAP data",
                )?;
                output.push(output[output.len() - self.period]);
            }
            self.written += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn decodes_the_upstream_fixture_within_the_caller_limit() {
        // eafer/libzbitmap test/files/002-compressed, as swift-anisette's test uses it.
        let stream = STANDARD
            .decode("WkJNCS0AAKAAABgAABgAABgAAGFhYWFhYWFheDXvNA8AAPEPAAAAAAAAAAAAAAAAAAYAAAAAAA==")
            .unwrap();
        let mut expected = vec![0x61u8; 158];
        expected.extend_from_slice(b"xa");
        assert_eq!(decode(&stream, 160).unwrap(), expected);
        assert_eq!(decode(&stream, 1024).unwrap(), expected);
        assert!(decode(&stream, 159).is_err());
    }

    #[test]
    fn rejects_malformed_chunks_and_invalid_limits() {
        let zero_length_chunk = [0x5a, 0x42, 0x4d, 9, 0, 0, 0, 1, 0, 0];
        assert!(decode(&zero_length_chunk, 1).is_err());
        let empty = [0x5a, 0x42, 0x4d, 9, 6, 0, 0, 0, 0, 0];
        assert_eq!(decode(&empty, 1).unwrap(), Vec::<u8>::new());
        for limit in [0, (64 << 20) + 1] {
            assert!(decode(&empty, limit).is_err());
        }
    }

    #[test]
    fn stored_chunks_are_copied() {
        let mut stream = b"ZBM\x09".to_vec();
        stream.extend_from_slice(&[9, 0, 0, 3, 0, 0, b'a', b'b', b'c']);
        stream.extend_from_slice(&[6, 0, 0, 0, 0, 0]);
        assert_eq!(decode(&stream, 3).unwrap(), b"abc");
        assert!(decode(&stream, 2).is_err());
    }
}
