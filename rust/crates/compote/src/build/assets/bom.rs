//! The container of an `Assets.car`: a "bill of materials" store of numbered blocks, some of
//! them trees, found by name. Big-endian, unlike what CoreUI puts in the blocks.
//!
//! Ported from AssetKit (MIT, see LICENSE.AssetKit), whose `docs/coreui-970-format.md` says
//! which details iOS and App Store Connect insist on.

use anyhow::{Result, ensure};

/// Appends numbers to a buffer.
pub trait Put {
    fn be16(&mut self, value: u16);
    fn be32(&mut self, value: u32);
    fn le16(&mut self, value: u16);
    fn le32(&mut self, value: u32);
    /// `text` in `length` bytes, cut at a character if it is longer, then zeros.
    fn padded(&mut self, text: &str, length: usize);
    fn zeros(&mut self, count: usize);
}

impl Put for Vec<u8> {
    fn be16(&mut self, value: u16) {
        self.extend(value.to_be_bytes());
    }
    fn be32(&mut self, value: u32) {
        self.extend(value.to_be_bytes());
    }
    fn le16(&mut self, value: u16) {
        self.extend(value.to_le_bytes());
    }
    fn le32(&mut self, value: u32) {
        self.extend(value.to_le_bytes());
    }
    fn padded(&mut self, text: &str, length: usize) {
        // The last byte stays zero: CoreUI reads C strings.
        let mut end = text.len().min(length - 1);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.extend(&text.as_bytes()[..end]);
        self.zeros(length - end);
    }
    fn zeros(&mut self, count: usize) {
        self.resize(self.len() + count, 0);
    }
}

pub struct Bom {
    /// Block 0 is empty.
    blocks: Vec<Vec<u8>>,
    /// In the order they are set, which CoreUI depends on.
    variables: Vec<(&'static str, u32)>,
}

struct Entry {
    value: u32,
    key: u32,
    /// The key itself, in a tree whose keys have one length.
    copy: Vec<u8>,
}

/// `end` is the child after the last key, for a page of pages.
fn page_block(
    entries: &[Entry],
    size: usize,
    is_leaf: bool,
    next: u32,
    previous: u32,
    end: u32,
) -> Vec<u8> {
    let copies: usize = entries.iter().map(|e| e.copy.len()).sum();
    let mut page = Vec::with_capacity(size + copies);
    page.be16(u16::from(is_leaf));
    page.be16(entries.len() as u16);
    page.be32(next);
    page.be32(previous);
    for entry in entries {
        page.be32(entry.value);
        page.be32(entry.key);
    }
    page.be32(end);
    for entry in entries {
        page.extend(&entry.copy);
    }
    page.resize(size + copies, 0);
    page
}

impl Bom {
    pub fn new() -> Self {
        Self {
            blocks: vec![Vec::new()],
            variables: Vec::new(),
        }
    }

    fn add(&mut self, data: Vec<u8>) -> u32 {
        self.blocks.push(data);
        (self.blocks.len() - 1) as u32
    }

    pub fn block(&mut self, name: &'static str, data: Vec<u8>) {
        let id = self.add(data);
        self.variables.push((name, id));
    }

    /// A tree with its keys in blocks of their own.
    pub fn tree(&mut self, name: &'static str, mut entries: Vec<(Vec<u8>, Vec<u8>)>) -> Result<()> {
        // CoreUI searches by the bytes of the keys.
        entries.sort();
        // Keys of one length are repeated after the entries, and the header gives the length:
        // App Store Connect reads them there.
        let length = entries.first().map(|(k, _)| k.len());
        let fixed = length.filter(|l| entries.iter().all(|(k, _)| k.len() == *l));
        let count = entries.len();
        let mut leaf = Vec::new();
        for (key, value) in entries {
            // The value first: iOS finds nothing when its block has the higher number.
            let value = self.add(value);
            let copy = if fixed.is_some() {
                key.clone()
            } else {
                Vec::new()
            };
            leaf.push(Entry {
                value,
                key: self.add(key),
                copy,
            });
        }
        let key_length = fixed.map_or(u32::MAX, |l| l as u32);
        self.pages(name, leaf, count, 4096, false, key_length)
    }

    /// A tree whose keys are numbers, in the entries themselves.
    pub fn number_tree(
        &mut self,
        name: &'static str,
        mut entries: Vec<(u32, Vec<u8>)>,
    ) -> Result<()> {
        entries.sort();
        let count = entries.len();
        let leaf = entries
            .into_iter()
            .map(|(key, value)| Entry {
                value: self.add(value),
                key,
                copy: Vec::new(),
            })
            .collect();
        self.pages(name, leaf, count, 1024, true, 0)
    }

    /// The pages of a tree, and its header. A page that has all the entries is the root;
    /// otherwise the root has the pages, with the last key of each but the last.
    fn pages(
        &mut self,
        name: &'static str,
        entries: Vec<Entry>,
        count: usize,
        size: usize,
        numbers: bool,
        key_length: u32,
    ) -> Result<()> {
        let most = (size - 16) / 8;
        let pages: Vec<&[Entry]> = if entries.is_empty() {
            vec![&[]]
        } else {
            entries.chunks(most).collect()
        };
        ensure!(
            pages.len() <= most,
            "{count} entries in {name} are more than an asset catalog compiled by compote can hold"
        );
        let first = self.blocks.len() as u32;
        let last = first + pages.len() as u32 - 1;
        for (number, page) in (first..).zip(&pages) {
            let next = if number == last { 0 } else { number + 1 };
            let previous = if number == first { 0 } else { number - 1 };
            self.add(page_block(page, size, true, next, previous, 0));
        }
        let root = if first == last {
            first
        } else {
            let children: Vec<Entry> = (first..last)
                .zip(&pages)
                .filter_map(|(number, page)| {
                    let entry = page.last()?;
                    Some(Entry {
                        value: number,
                        key: entry.key,
                        copy: entry.copy.clone(),
                    })
                })
                .collect();
            self.add(page_block(&children, size, false, 0, 0, last))
        };

        let mut header = b"tree".to_vec();
        header.be32(1);
        header.be32(root);
        header.be32(size as u32);
        header.be32(count as u32);
        header.push(u8::from(numbers));
        header.be32(key_length);
        header.zeros(4);
        self.block(name, header);
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        let total: usize = self.blocks.iter().map(Vec::len).sum();
        ensure!(
            total < 1 << 31,
            "the compiled asset catalog would be larger than 2 GB"
        );
        let mut index = Vec::new();
        index.be32(self.blocks.len() as u32);
        let mut out = vec![0; 512];
        for (number, block) in self.blocks.iter().enumerate() {
            index.be32(if number == 0 { 0 } else { out.len() as u32 });
            index.be32(block.len() as u32);
            out.extend(block);
            // Every block of Apple's is at a multiple of 16.
            out.resize(out.len().next_multiple_of(16), 0);
        }
        // The list of free blocks: none, and two empty places. A reader looks for it here, and
        // would take what follows for it.
        index.zeros(4 + 2 * 8);
        let mut variables = Vec::new();
        variables.be32(self.variables.len() as u32);
        for (name, block) in &self.variables {
            variables.be32(*block);
            variables.push(name.len() as u8);
            variables.extend(name.as_bytes());
        }
        let mut header = b"BOMStore".to_vec();
        header.be32(1);
        // Without the empty block 0.
        header.be32(self.blocks.len() as u32 - 1);
        header.be32(out.len() as u32);
        header.be32(index.len() as u32);
        header.be32((out.len() + index.len()) as u32);
        header.be32(variables.len() as u32);
        out[..header.len()].copy_from_slice(&header);
        out.extend(index);
        out.extend(variables);
        Ok(out)
    }
}
