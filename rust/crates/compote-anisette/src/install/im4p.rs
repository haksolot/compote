//! The kernel cache's IM4P envelope (swift-anisette's `KernelAsset`): a DER
//! `SEQUENCE { "IM4P", "krnl", description, OCTET STRING payload,
//! [SEQUENCE { INTEGER 1 (LZFSE), INTEGER decoded size }] }`.

use crate::error::{Error, Result, bail, require};

use super::codec::lzfse_decoded;

/// The decompressed kernel collection.
pub(crate) fn kernel_collection(data: &[u8]) -> Result<Vec<u8>> {
    let (payload, size) = envelope(data)?;
    let size = size.ok_or_else(|| Error::new("Kernel payload does not declare an LZFSE size"))?;
    lzfse_decoded(payload, size, false)
}

pub(crate) fn envelope(data: &[u8]) -> Result<(&[u8], Option<usize>)> {
    let (tag, root, rest) = element(data)?;
    require(tag == 0x30 && rest.is_empty(), "Invalid IM4P container")?;
    let mut fields = root;
    let mut next = |expected: u8| -> Result<&[u8]> {
        let (tag, content, rest) = element(fields)?;
        require(tag == expected, "Invalid IM4P kernel payload")?;
        fields = rest;
        Ok(content)
    };
    let magic = next(0x16)?;
    let kind = next(0x16)?;
    next(0x16)?; // Description.
    let payload = next(0x04)?;
    require(
        magic == b"IM4P" && kind == b"krnl",
        "Invalid IM4P kernel payload",
    )?;
    // Optional compression record: algorithm 1 is LZFSE, followed by the decoded size.
    let mut size = None;
    if let Ok((0x30, record, _)) = element(fields)
        && let Ok((0x02, algorithm, rest)) = element(record)
        && integer(algorithm).ok() == Some(1)
    {
        let (tag, value, _) = element(rest)?;
        require(tag == 0x02, "Invalid IM4P compression record")?;
        size = Some(integer(value)?);
    }
    Ok((payload, size))
}

/// One DER element: tag, contents, and the bytes after it. Definite lengths only.
fn element(data: &[u8]) -> Result<(u8, &[u8], &[u8])> {
    require(data.len() >= 2, "Truncated DER element")?;
    let tag = data[0];
    require(tag & 0x1f != 0x1f, "Unsupported DER tag")?;
    let (length, header) = match data[1] {
        short if short < 0x80 => (short as usize, 2),
        0x80 => bail!("Indefinite DER length"),
        long => {
            let count = (long & 0x7f) as usize;
            require(count <= 8 && data.len() >= 2 + count, "Invalid DER length")?;
            let mut length = 0u64;
            for &byte in &data[2..2 + count] {
                length = length << 8 | u64::from(byte);
            }
            require(
                length >= 0x80 && data[2] != 0 && length <= usize::MAX as u64,
                "Non-minimal DER length",
            )?;
            (length as usize, 2 + count)
        }
    };
    require(
        length <= data.len() - header,
        "DER element exceeds its container",
    )?;
    Ok((
        tag,
        &data[header..header + length],
        &data[header + length..],
    ))
}

/// A non-negative DER INTEGER that fits a `usize`.
fn integer(content: &[u8]) -> Result<usize> {
    require(
        !content.is_empty() && content[0] & 0x80 == 0 && content.len() <= 9,
        "Invalid DER integer",
    )?;
    require(
        content.len() == 1 || content[0] != 0 || content[1] & 0x80 != 0,
        "Non-minimal DER integer",
    )?;
    let value = content.iter().fold(0u128, |v, &b| v << 8 | u128::from(b));
    usize::try_from(value).map_err(|_| Error::new("DER integer exceeds host range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if content.len() < 0x80 {
            out.push(content.len() as u8);
        } else {
            let bytes = (content.len() as u32).to_be_bytes();
            let skip = bytes.iter().position(|&b| b != 0).unwrap();
            out.push(0x80 | (4 - skip) as u8);
            out.extend_from_slice(&bytes[skip..]);
        }
        out.extend_from_slice(content);
        out
    }

    fn int(value: u32) -> Vec<u8> {
        let mut bytes = value.to_be_bytes().to_vec();
        while bytes.len() > 1 && bytes[0] == 0 && bytes[1] & 0x80 == 0 {
            bytes.remove(0);
        }
        if bytes[0] & 0x80 != 0 {
            bytes.insert(0, 0);
        }
        der(0x02, &bytes)
    }

    fn im4p(kind: &[u8], payload: &[u8], record: Option<Vec<u8>>) -> Vec<u8> {
        let mut fields = [
            der(0x16, b"IM4P"),
            der(0x16, kind),
            der(0x16, b"kernel"),
            der(0x04, payload),
        ]
        .concat();
        if let Some(record) = record {
            fields.extend_from_slice(&der(0x30, &record));
        }
        der(0x30, &fields)
    }

    #[test]
    fn decodes_an_lzfse_kernel_payload() {
        let plain = b"kernel collection ".repeat(200);
        let mut packed = vec![];
        lzfse_rust::encode_bytes(&plain, &mut packed).unwrap();
        let record = [int(1), int(plain.len() as u32)].concat();
        let data = im4p(b"krnl", &packed, Some(record));
        assert_eq!(kernel_collection(&data).unwrap(), plain);
    }

    #[test]
    fn rejects_other_payloads_and_malformed_envelopes() {
        let record = [int(1), int(10)].concat();
        assert!(envelope(&im4p(b"ibot", b"x", Some(record.clone()))).is_err());
        let bare = im4p(b"krnl", b"x", None);
        let (payload, size) = envelope(&bare).unwrap();
        assert_eq!((payload, size), (&b"x"[..], None));
        assert!(kernel_collection(&im4p(b"krnl", b"x", None)).is_err());
        let mut trailing = im4p(b"krnl", b"x", Some(record));
        trailing.push(0);
        assert!(envelope(&trailing).is_err());
        assert!(envelope(&[0x30, 0x85, 1, 2, 3, 4, 5]).is_err());
        assert!(integer(&[0, 1]).is_err());
        assert!(integer(&[0x80]).is_err());
        assert_eq!(integer(&[0, 0x80]).unwrap(), 128);
    }
}
