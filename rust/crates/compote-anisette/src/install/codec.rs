//! The decoders the restore image needs: LZFSE and LZVN (AEA segments, decmpfs
//! blocks, the kernel cache) and raw DEFLATE (the deflated kernel ZIP member).

use crate::error::{Result, require};

/// Decodes an LZFSE stream, or a raw LZVN stream when `lzvn`, that must produce
/// exactly `size` bytes.
pub(crate) fn lzfse_decoded(data: &[u8], size: usize, lzvn: bool) -> Result<Vec<u8>> {
    require(size > 0 && size <= 256 << 20, "Invalid LZFSE output size")?;
    let mut output = Vec::with_capacity(size);
    if lzvn {
        let output = lzvn_decoded(data, size)?;
        require(output.len() == size, "Invalid LZFSE/LZVN data")?;
        return Ok(output);
    }
    let decoded = lzfse_rust::decode_bytes(data, &mut output);
    require(
        decoded.is_ok() && output.len() == size,
        "Invalid LZFSE/LZVN data",
    )?;
    Ok(output)
}

/// Apple's LZVN, as `lzvn_decode_buffer` runs it: decoding ends at the end-of-stream
/// opcode, when `size` bytes are out, or when the input runs short. Only the
/// output length tells a complete stream; distances must stay inside the output.
fn lzvn_decoded(data: &[u8], size: usize) -> Result<Vec<u8>> {
    let invalid = || crate::error::Error::new("Invalid LZFSE/LZVN data");
    let mut output: Vec<u8> = Vec::with_capacity(size);
    let mut position = 0;
    let mut distance = 0usize;
    while output.len() < size {
        let Some(&opcode) = data.get(position) else {
            break;
        };
        let byte = |at: usize| data.get(position + at).copied().map(usize::from);
        // (opcode length, literals, match length, new distance or None for the previous one)
        let (length, literals, matched, new_distance) = match opcode {
            0x06 => break,
            0x0e | 0x16 => (1, 0, 0, None),
            0x70..=0x7f | 0xd0..=0xdf => return Err(invalid()),
            0xa0..=0xbf => {
                let (Some(b1), Some(b2)) = (byte(1), byte(2)) else {
                    break;
                };
                let op = usize::from(opcode);
                let matched = ((op & 7) << 2 | (b1 & 3)) + 3;
                (3, (op >> 3) & 3, matched, Some(b2 << 6 | b1 >> 2))
            }
            0xe0 => {
                let Some(b1) = byte(1) else { break };
                (2, b1 + 16, 0, None)
            }
            0xe1..=0xef => (1, usize::from(opcode & 0xf), 0, None),
            0xf0 => {
                let Some(b1) = byte(1) else { break };
                (2, 0, b1 + 16, None)
            }
            0xf1..=0xff => (1, 0, usize::from(opcode & 0xf), None),
            _ => {
                let op = usize::from(opcode);
                let (literals, matched) = (op >> 6 & 3, (op >> 3 & 7) + 3);
                match op & 7 {
                    // pre_d with no literals is reserved (eos and nop above).
                    6 if literals == 0 => return Err(invalid()),
                    6 => (1, literals, matched, None),
                    7 => {
                        let (Some(b1), Some(b2)) = (byte(1), byte(2)) else {
                            break;
                        };
                        (3, literals, matched, Some(b1 | b2 << 8))
                    }
                    _ => {
                        let Some(b1) = byte(1) else { break };
                        (2, literals, matched, Some((op & 7) << 8 | b1))
                    }
                }
            }
        };
        if data.len() < position + length + literals {
            break;
        }
        let start = position + length;
        let take = literals.min(size - output.len());
        output.extend_from_slice(&data[start..start + take]);
        position = start + literals;
        if let Some(new) = new_distance {
            distance = new;
        }
        if matched > 0 {
            require(
                distance > 0 && distance <= output.len(),
                "Invalid LZFSE/LZVN data",
            )?;
            for _ in 0..matched.min(size - output.len()) {
                output.push(output[output.len() - distance]);
            }
        }
    }
    Ok(output)
}

/// Inflates a raw DEFLATE stream (no zlib header), as stored in ZIP members.
pub(crate) fn inflated(data: &[u8], size: usize) -> Result<Vec<u8>> {
    require(size > 0 && size <= 256 << 20, "Invalid decompression size")?;
    let output = miniz_oxide::inflate::decompress_to_vec_with_limit(data, size);
    require(
        matches!(&output, Ok(bytes) if bytes.len() == size),
        "Invalid compressed data",
    )?;
    Ok(output.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzfse_round_trips_and_checks_the_size() {
        let plain: Vec<u8> = (0..20000u32).map(|i| (i % 251) as u8).collect();
        let mut encoded = vec![];
        lzfse_rust::encode_bytes(&plain, &mut encoded).unwrap();
        assert_eq!(lzfse_decoded(&encoded, plain.len(), false).unwrap(), plain);
        assert!(lzfse_decoded(&encoded, plain.len() - 1, false).is_err());
        assert!(lzfse_decoded(&encoded[..encoded.len() / 2], plain.len(), false).is_err());
    }

    #[test]
    fn raw_lzvn_streams_decode() {
        // Literals "abc" (sml_l), then end-of-stream.
        let stream = [0xe3, b'a', b'b', b'c', 0x06, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(lzfse_decoded(&stream, 3, true).unwrap(), b"abc");
        assert!(lzfse_decoded(&stream, 4, true).is_err());
        // sml_d: 2 literals "ab", then a 4-byte match at distance 2 (overlapping copy);
        // sml_m: 3 more at the previous distance; lrg_d: 1 literal, match 3 at distance 7.
        let stream = [
            0x88, 0x02, b'a', b'b', 0xf3, 0x47, 0x07, 0x00, b'x', 0x06, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(lzfse_decoded(&stream, 13, true).unwrap(), b"ababababaxbab");
        // decmpfs blocks stop once the block is full, with no end-of-stream opcode.
        let full = [0xe3, b'a', b'b', b'c', 0xe1, b'd'];
        assert_eq!(lzfse_decoded(&full, 3, true).unwrap(), b"abc");
        assert_eq!(lzfse_decoded(&full, 4, true).unwrap(), b"abcd");
        // A distance reaching before the output, an undefined opcode, a truncated stream.
        assert!(lzfse_decoded(&[0x08, 0x05, 0x06], 3, true).is_err());
        assert!(lzfse_decoded(&[0x70, 0, 0], 3, true).is_err());
        assert!(lzfse_decoded(&[0xe3, b'a'], 3, true).is_err());
    }

    #[test]
    fn deflate_members_inflate_to_their_declared_size() {
        let plain = b"restore image member restore image member".repeat(20);
        let deflated = miniz_oxide::deflate::compress_to_vec(&plain, 6);
        assert_eq!(inflated(&deflated, plain.len()).unwrap(), plain);
        assert!(inflated(&deflated, plain.len() + 1).is_err());
        assert!(inflated(&deflated, plain.len() - 1).is_err());
    }
}
