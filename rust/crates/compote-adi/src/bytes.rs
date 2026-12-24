//! Little-endian access to byte buffers, within their bounds.

use crate::error::{Error, Result};

fn range(offset: usize, size: usize) -> Option<std::ops::Range<usize>> {
    Some(offset..offset.checked_add(size)?)
}

fn outside() -> Error {
    Error::new("Binary range exceeds buffer")
}

pub(crate) fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    let bytes = range(offset, 4)
        .and_then(|r| data.get(r))
        .ok_or_else(outside)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

pub(crate) fn u64_at(data: &[u8], offset: usize) -> Result<u64> {
    let bytes = range(offset, 8)
        .and_then(|r| data.get(r))
        .ok_or_else(outside)?;
    Ok(u64::from_le_bytes(bytes.try_into().unwrap()))
}

pub(crate) fn put_u64(data: &mut [u8], offset: usize, value: u64) -> Result<()> {
    let bytes = range(offset, 8)
        .and_then(|r| data.get_mut(r))
        .ok_or_else(outside)?;
    bytes.copy_from_slice(&value.to_le_bytes());
    Ok(())
}
