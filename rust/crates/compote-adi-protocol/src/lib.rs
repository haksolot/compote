//! What compote and compote-adi say to each other: see README.md, which describes the bytes.

mod error;
mod message;

pub use error::{Error, Result, add_signed, guest_add, guest_align, require};
pub use message::{Fields, Reply, Request, greeting, read_greeting};

use std::collections::BTreeMap;

/// Changes with anything README.md describes.
pub const PROTOCOL: u32 = 1;

/// Where the functions the program provides to Apple's code are, 16 bytes for each.
pub const SERVICES_BASE: u64 = 0x7ff8_8000_0000;

/// The virtual Mac, but for its images.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Mac {
    pub sysctls: BTreeMap<String, String>,
    pub entries: BTreeMap<String, u64>,
    pub imports: BTreeMap<String, u64>,
    pub exports: BTreeMap<String, u64>,
    /// Address of each prelinked shared-cache function stub, and its target.
    pub functions: BTreeMap<u64, u64>,
    /// Address of each prelinked shared-cache pointer slot, and its target.
    pub slots: BTreeMap<u64, u64>,
    pub icxs: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub address: u64,
    pub size: u64,
    pub offset: usize,
    pub length: usize,
}

/// One of Apple's images, ready to be mapped.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub name: String,
    pub segments: Vec<Segment>,
    pub data: Vec<u8>,
}
