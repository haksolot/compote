//! Bounds-checked little-endian access to byte buffers.

use crate::error::{Error, Result, require};

pub(crate) fn check_range(data: &[u8], offset: usize, size: usize) -> Result<()> {
    require(
        offset <= data.len() && size <= data.len() - offset,
        "Binary range exceeds buffer",
    )
}

pub(crate) fn slice(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    check_range(data, offset, size)?;
    Ok(&data[offset..offset + size])
}

pub(crate) fn u16_at(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        slice(data, offset, 2)?.try_into().unwrap(),
    ))
}

pub(crate) fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        slice(data, offset, 4)?.try_into().unwrap(),
    ))
}

pub(crate) fn u64_at(data: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        slice(data, offset, 8)?.try_into().unwrap(),
    ))
}

pub(crate) fn put_u64(data: &mut [u8], offset: usize, value: u64) -> Result<()> {
    check_range(data, offset, 8)?;
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

pub(crate) fn c_string(data: &[u8], offset: usize, end: usize) -> Result<String> {
    require(
        offset <= end && end <= data.len(),
        "Invalid binary string range",
    )?;
    let bytes = &data[offset..end];
    let zero = bytes
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| Error::new("Unterminated binary string"))?;
    Ok(String::from_utf8_lossy(&bytes[..zero]).into_owned())
}

pub(crate) struct Cursor<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub fn byte(&mut self) -> Result<u8> {
        check_range(self.data, self.pos, 1)?;
        self.pos += 1;
        Ok(self.data[self.pos - 1])
    }

    pub fn uleb(&mut self) -> Result<u64> {
        let mut value = 0u64;
        for shift in (0..=63).step_by(7) {
            let byte = self.byte()?;
            require(shift < 63 || byte <= 1, "ULEB128 overflows")?;
            value |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return Ok(value);
            }
        }
        Err(Error::new("Invalid ULEB128"))
    }

    pub fn sleb(&mut self) -> Result<i64> {
        let mut value = 0u64;
        for shift in (0..=63).step_by(7) {
            let byte = self.byte()?;
            require(shift < 63 || byte == 0 || byte == 127, "SLEB128 overflows")?;
            value |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                if byte & 64 != 0 && shift < 63 {
                    value |= u64::MAX << (shift + 7);
                }
                return Ok(value as i64);
            }
        }
        Err(Error::new("Invalid SLEB128"))
    }

    pub fn c_string(&mut self) -> Result<String> {
        let text = c_string(self.data, self.pos, self.data.len())?;
        let zero = self.data[self.pos..]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(0);
        self.pos += zero + 1;
        Ok(text)
    }
}
