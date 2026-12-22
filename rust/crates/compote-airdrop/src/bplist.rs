//! A bounded reader of binary plists.
//!
//! The plist crate writes compote's messages but does not read the other device's: in a
//! binary plist an object can be referred to many times, so a few hundred bytes can describe
//! more values than there is memory, and nesting has no limit. Here what is built is counted
//! as it is built.

use std::collections::BTreeMap;

use crate::Error;

/// The largest message read. A preview picture is most of a real one.
pub const MAX_BODY: usize = 4 << 20;
/// What it may unfold to. A file in an /Ask is 13 values.
const MAX_VALUES: usize = 1 << 17;
const MAX_BYTES: usize = 2 * MAX_BODY;
/// AirDrop's messages nest 4 deep.
const MAX_DEPTH: usize = 32;

const TRAILER: usize = 32;

pub type Dict = BTreeMap<String, Value>;

#[derive(Debug)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Data(Vec<u8>),
    String(String),
    Array(Vec<Value>),
    Dict(Dict),
    /// A type no AirDrop message uses: null, real, date, uid, set, or an integer over 63 bits.
    Other,
}

pub fn read(body: &[u8]) -> Result<Value, Error> {
    if body.len() > MAX_BODY {
        return Err(Error::Message("too large"));
    }
    if !body.starts_with(b"bplist00") || body.len() < 8 + TRAILER {
        return Err(Error::Message("not a binary plist"));
    }
    let (objects, trailer) = body.split_at(body.len() - TRAILER);
    let mut reader = Reader {
        body: objects,
        offset_size: usize::from(trailer[6]),
        ref_size: usize::from(trailer[7]),
        count: uint(&trailer[8..16])?,
        table: uint(&trailer[24..32])?,
        values: MAX_VALUES,
        bytes: MAX_BYTES,
    };
    if !(1..=8).contains(&reader.offset_size) || !(1..=8).contains(&reader.ref_size) {
        return Err(MALFORMED);
    }
    reader.value(uint(&trailer[16..24])?, 0)
}

const MALFORMED: Error = Error::Message("malformed plist");
const TOO_MUCH: Error = Error::Message("plist unfolds to too much");

struct Reader<'a> {
    /// Everything before the trailer.
    body: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    count: usize,
    table: usize,
    /// What may still be built.
    values: usize,
    bytes: usize,
}

impl<'a> Reader<'a> {
    fn slice(&self, at: usize, len: usize) -> Result<&'a [u8], Error> {
        at.checked_add(len)
            .and_then(|end| self.body.get(at..end))
            .ok_or(MALFORMED)
    }

    /// `len` bytes of a string or of data, counted.
    fn content(&mut self, at: usize, len: usize) -> Result<&'a [u8], Error> {
        let content = self.slice(at, len)?;
        self.bytes = self.bytes.checked_sub(len).ok_or(TOO_MUCH)?;
        Ok(content)
    }

    fn value(&mut self, index: usize, depth: usize) -> Result<Value, Error> {
        if index >= self.count {
            return Err(MALFORMED);
        }
        if depth > MAX_DEPTH {
            return Err(Error::Message("plist nested too deep"));
        }
        self.values = self.values.checked_sub(1).ok_or(TOO_MUCH)?;
        let entry = index
            .checked_mul(self.offset_size)
            .and_then(|o| o.checked_add(self.table))
            .ok_or(MALFORMED)?;
        let at = uint(self.slice(entry, self.offset_size)?)?;
        let marker = self.slice(at, 1)?[0];
        let (kind, low) = (marker >> 4, marker & 0x0f);
        Ok(match kind {
            0x0 if low == 8 => Value::Bool(false),
            0x0 if low == 9 => Value::Bool(true),
            0x1 if low <= 4 => integer(self.slice(at + 1, 1 << low)?),
            0x4 => {
                let (at, len) = self.length(at, low)?;
                Value::Data(self.content(at, len)?.to_vec())
            }
            // 7 is UTF-8, which newer systems can write.
            0x5 | 0x7 => {
                let (at, len) = self.length(at, low)?;
                let text = std::str::from_utf8(self.content(at, len)?);
                Value::String(text.map_err(|_| MALFORMED)?.to_owned())
            }
            0x6 => {
                let (at, len) = self.length(at, low)?;
                let text = self.content(at, len.checked_mul(2).ok_or(MALFORMED)?)?;
                let units = text
                    .chunks_exact(2)
                    .map(|unit| u16::from_be_bytes([unit[0], unit[1]]));
                let text: Result<String, _> = char::decode_utf16(units).collect();
                Value::String(text.map_err(|_| MALFORMED)?)
            }
            0xa => {
                let (at, len) = self.length(at, low)?;
                let mut array = Vec::new();
                for item in self.references(at, len)? {
                    array.push(self.value(uint(item)?, depth + 1)?);
                }
                Value::Array(array)
            }
            0xd => {
                let (at, len) = self.length(at, low)?;
                let references = self.references(at, len.checked_mul(2).ok_or(MALFORMED)?)?;
                let mut dict = Dict::new();
                for (key, item) in references.clone().zip(references.skip(len)) {
                    let Value::String(key) = self.value(uint(key)?, depth + 1)? else {
                        return Err(MALFORMED);
                    };
                    dict.insert(key, self.value(uint(item)?, depth + 1)?);
                }
                Value::Dict(dict)
            }
            _ => Value::Other,
        })
    }

    /// The length of the object at `at`, and where its content starts.
    fn length(&self, at: usize, low: u8) -> Result<(usize, usize), Error> {
        if low != 0x0f {
            return Ok((at + 1, usize::from(low)));
        }
        let size = self.slice(at + 1, 1)?[0];
        if size >> 4 != 1 || size & 0x0f > 3 {
            return Err(MALFORMED);
        }
        let size = 1 << (size & 0x0f);
        Ok((at + 2 + size, uint(self.slice(at + 2, size)?)?))
    }

    fn references(
        &self,
        at: usize,
        count: usize,
    ) -> Result<impl Iterator<Item = &'a [u8]> + Clone + use<'a>, Error> {
        let len = count.checked_mul(self.ref_size).ok_or(MALFORMED)?;
        Ok(self.slice(at, len)?.chunks_exact(self.ref_size))
    }
}

/// A big-endian number of at most 8 bytes.
fn uint(bytes: &[u8]) -> Result<usize, Error> {
    let value = bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
    usize::try_from(value).map_err(|_| MALFORMED)
}

/// Of 1, 2 or 4 bytes without a sign, or of 8 or 16 with one.
fn integer(bytes: &[u8]) -> Value {
    let first = if bytes.len() >= 8 && bytes[0] & 0x80 != 0 {
        -1
    } else {
        0
    };
    let value = bytes
        .iter()
        .fold(first, |n: i128, b| n << 8 | i128::from(*b));
    i64::try_from(value).map_or(Value::Other, Value::Int)
}
