//! The read-only APFS subset Apple's pinned restore volumes use: physical object
//! maps, virtual and sealed filesystem trees, physical extent trees, and
//! decmpfs-compressed files (swift-anisette's `APFSTree` and `APFSFile`).
//!
//! Adapted from go-apfs v1.0.29 (Copyright 2020-2026 blacktop), Apache-2.0, through
//! swift-anisette's Swift translation.

use std::collections::HashSet;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::bytes::{check_range, slice, u16_at, u32_at, u64_at};
use crate::error::{Error, Result, bail, guest_add, require};

use super::codec::lzfse_decoded;
use super::file::{AssetFile, DataCache};
use super::lzbitmap;

const BLOCK: u64 = 4096;

#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

impl Record {
    fn object(&self) -> Result<u64> {
        Ok(u64_at(&self.key, 0)? & 0x0fff_ffff_ffff_ffff)
    }

    fn kind(&self) -> Result<u64> {
        Ok(u64_at(&self.key, 0)? >> 60)
    }
}

#[derive(Debug)]
pub(crate) struct Node {
    pub flags: u16,
    pub level: u16,
    pub records: Vec<Record>,
}

pub(crate) struct ApfsTree {
    pub source: AssetFile,
    cache: DataCache,
    omap: u64,
    transaction: u64,
    root_oid: u64,
    root: u64,
    extent_root: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    pub logical: u64,
    pub physical: u64,
    pub length: u64,
}

impl Extent {
    /// A file-extent record (`j_file_extent_key_t` / `j_file_extent_val_t`, or the
    /// physical extent tree's `fext` pair, which share the layout).
    fn from_record(record: &Record) -> Result<Self> {
        Ok(Self {
            logical: u64_at(&record.key, 8)?,
            physical: u64_at(&record.value, 8)?,
            length: u64_at(&record.value, 0)? & 0x00ff_ffff_ffff_ffff,
        })
    }
}

impl ApfsTree {
    pub fn open(source: AssetFile) -> Result<Self> {
        let mut tree = Self {
            source,
            cache: DataCache::new(16 << 20),
            omap: 0,
            transaction: 0,
            root_oid: 0,
            root: 0,
            extent_root: 0,
        };
        let mut container = tree.block(0, None)?;
        require(
            u32_at(&container, 32)? == 0x4253_584e && u32_at(&container, 36)? == 4096,
            "Unsupported APFS container",
        )?;
        let count = u32_at(&container, 104)? as u64;
        let base = u64_at(&container, 112)?;
        let blocks = tree.source.size / BLOCK;
        require(
            count <= 4096 && base <= blocks && count <= blocks - base,
            "Unsupported APFS checkpoint area",
        )?;
        for index in 0..count {
            // Checkpoint slots may be unused or from an incomplete transaction.
            let candidate = tree
                .source
                .read(guest_add(base, index)? * BLOCK, BLOCK as usize)?;
            if u32_at(&candidate, 32)? == 0x4253_584e
                && checksum(&candidate)
                && u64_at(&candidate, 16)? > u64_at(&container, 16)?
            {
                container = Arc::new(candidate);
            }
        }
        let container_map = tree.block(u64_at(&container, 160)?, None)?;
        let container_root = u64_at(&container_map, 48)?;
        let volume_oid = u64_at(&container, 184)?;
        require(volume_oid != 0, "APFS container has no volume")?;
        let volume_address = tree.mapping(container_root, volume_oid, u64_at(&container, 16)?)?;
        let volume = tree.block(volume_address, None)?;
        require(u32_at(&volume, 32)? == 0x4253_5041, "Invalid APFS volume")?;
        let volume_map = tree.block(u64_at(&volume, 128)?, None)?;
        tree.omap = u64_at(&volume_map, 48)?;
        tree.transaction = u64_at(&volume_map, 16)?;
        tree.root_oid = u64_at(&volume, 136)?;
        tree.extent_root = u64_at(&volume, 1032)?;
        tree.root = tree.mapping(tree.omap, tree.root_oid, tree.transaction)?;
        Ok(tree)
    }

    fn block(&self, address: u64, hash: Option<&[u8]>) -> Result<Arc<Vec<u8>>> {
        require(
            address < self.source.size / BLOCK,
            "APFS block exceeds image",
        )?;
        let data = match self.cache.get(address) {
            Some(cached) => cached,
            None => {
                let data = self.source.read(address * BLOCK, BLOCK as usize)?;
                let sealed = data[..32].iter().all(|&b| b == 0) && u16_at(&data, 32)? & 0x10 != 0;
                require(sealed || checksum(&data), "APFS block checksum mismatch")?;
                let data = Arc::new(data);
                self.cache.insert(address, data.clone());
                data
            }
        };
        if let Some(hash) = hash {
            require(
                Sha256::digest(&data[..])[..] == *hash,
                "APFS child hash mismatch",
            )?;
        }
        Ok(data)
    }

    /// Resolves `object` at `transaction` through the object map rooted at `root`.
    fn mapping(&self, root: u64, object: u64, transaction: u64) -> Result<u64> {
        let mut address = root;
        let mut visited = HashSet::new();
        for _ in 0..32 {
            require(visited.insert(address), "Cycle in APFS object map")?;
            let node = node(&self.block(address, None)?)?;
            let mut selected = None;
            for record in &node.records {
                let oid = u64_at(&record.key, 0)?;
                let xid = u64_at(&record.key, 8)?;
                if oid < object || (oid == object && xid <= transaction) {
                    selected = Some(record);
                } else {
                    break;
                }
            }
            let Some(record) = selected else {
                bail!("Missing APFS object mapping")
            };
            if node.level == 0 {
                require(
                    u64_at(&record.key, 0)? == object && u32_at(&record.value, 0)? & 1 == 0,
                    "Deleted or missing APFS object",
                )?;
                return u64_at(&record.value, 8);
            }
            address = u64_at(&record.value, 0)?;
        }
        bail!("APFS object-map depth exceeds limit")
    }

    /// Every record of `object`, from the filesystem tree or the physical extent tree.
    pub fn records(&self, object: u64, extents: bool) -> Result<Vec<Record>> {
        let mut visited = HashSet::new();
        let root = if extents { self.extent_root } else { self.root };
        self.collect(root, object, extents, &mut visited, 0, None)
    }

    fn collect(
        &self,
        address: u64,
        object: u64,
        physical: bool,
        visited: &mut HashSet<u64>,
        depth: usize,
        hash: Option<&[u8]>,
    ) -> Result<Vec<Record>> {
        require(
            depth < 32 && visited.len() < 4096 && visited.insert(address),
            "APFS tree cycle or limit exceeded",
        )?;
        let node = node(&self.block(address, hash)?)?;
        let oid = |record: &Record| -> Result<u64> {
            if physical {
                u64_at(&record.key, 0)
            } else {
                record.object()
            }
        };
        if node.level == 0 {
            let mut result = vec![];
            for record in node.records {
                if oid(&record)? == object {
                    result.push(record);
                }
            }
            return Ok(result);
        }
        let mut result = vec![];
        for (index, record) in node.records.iter().enumerate() {
            let lower = oid(record)?;
            let upper = match node.records.get(index + 1) {
                Some(next) => oid(next)?,
                None => u64::MAX,
            };
            if object < lower || object > upper {
                continue;
            }
            let mut child = u64_at(&record.value, 0)?;
            let mut child_hash = None;
            if !physical {
                if node.flags & 8 != 0 {
                    child = guest_add(self.root_oid, child)?;
                    child_hash = Some(slice(&record.value, 8, 32)?.to_vec());
                }
                child = self.mapping(self.omap, child, self.transaction)?;
            }
            result.extend(self.collect(
                child,
                object,
                physical,
                visited,
                depth + 1,
                child_hash.as_deref(),
            )?);
        }
        Ok(result)
    }

    /// The records of the file at `path`, from the root directory (object 2).
    pub fn resolve(&self, path: &str) -> Result<Vec<Record>> {
        let mut object = 2;
        for component in path.split('/').filter(|c| !c.is_empty()) {
            let mut found = None;
            for record in self.records(object, false)? {
                if record.kind()? != 9 {
                    continue;
                }
                let length = (u32_at(&record.key, 8)? & 0x3ff) as usize;
                let name = slice(&record.key, 12, length)?;
                let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
                if &name[..end] == component.as_bytes() {
                    found = Some(u64_at(&record.value, 0)?);
                    break;
                }
            }
            object = found
                .ok_or_else(|| Error::new(format!("APFS path component missing: {component}")))?;
        }
        self.records(object, false)
    }

    pub fn data_extents(&self, object: u64) -> Result<Vec<Extent>> {
        let physical = self.extent_root != 0;
        let mut extents = vec![];
        for record in self.records(object, physical)? {
            if !physical && record.kind()? != 8 {
                continue;
            }
            extents.push(Extent::from_record(&record)?);
        }
        Ok(extents)
    }
}

/// Fletcher-64 as APFS stores it in each object header.
pub(crate) fn checksum(data: &[u8]) -> bool {
    if data.len() != 4096 {
        return false;
    }
    let modulus: u64 = 0xffff_ffff;
    let (mut sum, mut sum2) = (0u64, 0u64);
    for chunk in data[8..].chunks_exact(4) {
        sum = (sum + u64::from(u32::from_le_bytes(chunk.try_into().unwrap()))) % modulus;
        sum2 = (sum2 + sum) % modulus;
    }
    let first = modulus - (sum + sum2) % modulus;
    let second = modulus - (sum + first) % modulus;
    u64::from_le_bytes(data[..8].try_into().unwrap()) == first | second << 32
}

pub(crate) fn node(data: &[u8]) -> Result<Node> {
    require(data.len() == 4096, "Invalid APFS tree block size")?;
    let flags = u16_at(data, 32)?;
    let level = u16_at(data, 34)?;
    let count = u32_at(data, 36)? as usize;
    let table_offset = u16_at(data, 40)? as usize;
    let table_size = u16_at(data, 42)? as usize;
    let fixed = flags & 4 != 0;
    let stride = if fixed { 4 } else { 8 };
    let key_base = 56 + table_size;
    let value_end = data.len() - if flags & 1 == 0 { 0 } else { 40 };
    require(
        level < 32
            && count <= 1024
            && table_offset + count * stride <= table_size
            && key_base <= value_end,
        "Invalid APFS tree table",
    )?;
    let mut records = Vec::with_capacity(count);
    for index in 0..count {
        let location = 56 + table_offset + index * stride;
        let key_offset = u16_at(data, location)? as usize;
        let key_size = if fixed {
            16
        } else {
            u16_at(data, location + 2)? as usize
        };
        let value_offset = u16_at(data, location + if fixed { 2 } else { 4 })? as usize;
        let value_size = if fixed {
            if level > 0 { 8 } else { 16 }
        } else {
            u16_at(data, location + 6)? as usize
        };
        require(
            key_offset + key_size <= value_end - key_base
                && value_offset <= value_end - key_base
                && value_size <= value_offset
                && key_size >= 8,
            "Invalid APFS record bounds",
        )?;
        records.push(Record {
            key: slice(data, key_base + key_offset, key_size)?.to_vec(),
            value: slice(data, value_end - value_offset, value_size)?.to_vec(),
        });
    }
    Ok(Node {
        flags,
        level,
        records,
    })
}

/// Opens the file at `path`: its data stream, or its decmpfs-compressed resource fork.
pub(crate) fn open_file(path: &str, tree: &ApfsTree) -> Result<AssetFile> {
    let records = tree.resolve(path)?;
    let inode = records
        .iter()
        .find(|r| r.kind().ok() == Some(3))
        .map(|r| r.value.clone())
        .ok_or_else(|| Error::new("APFS file has no inode"))?;
    let (mut compression, mut resource) = (None, None);
    let mut extents = vec![];
    for record in &records {
        match record.kind()? {
            4 => {
                let length = u16_at(&record.key, 8)? as usize;
                let name = slice(&record.key, 10, length)?;
                let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
                let flags = u16_at(&record.value, 0)?;
                let size = u16_at(&record.value, 2)? as usize;
                let data = slice(&record.value, 4, size)?.to_vec();
                if name == b"com.apple.decmpfs" {
                    require(flags & 2 != 0, "Compression metadata must be embedded")?;
                    compression = Some(data);
                } else if name == b"com.apple.ResourceFork" {
                    require(flags & 1 != 0, "Resource fork must be a data stream")?;
                    resource = Some(data);
                }
            }
            8 => extents.push(Extent::from_record(record)?),
            _ => {}
        }
    }
    if let Some(compression) = compression {
        require(
            u32_at(&compression, 0)? == 0x636d_7066,
            "Invalid decmpfs metadata",
        )?;
        let resource =
            resource.ok_or_else(|| Error::new("Compressed APFS file has no resource fork"))?;
        let fork = extent_file(
            &tree.source,
            tree.data_extents(u64_at(&resource, 0)?)?,
            u64_at(&resource, 8)?,
        )?;
        return Decmpfs::open(fork, u64_at(&compression, 8)?, u32_at(&compression, 4)?);
    }
    let mut size = u64_at(&inode, 84)?;
    if inode.len() > 92 {
        let count = u16_at(&inode, 92)? as usize;
        let mut position = 96 + count * 4;
        check_range(&inode, 96, count * 4)?;
        for index in 0..count {
            let length = u16_at(&inode, 98 + index * 4)? as usize;
            check_range(&inode, position, length)?;
            if inode[96 + index * 4] == 8 {
                require(length >= 40, "Truncated inode data stream")?;
                size = u64_at(&inode, position)?;
            }
            position += (length + 7) & !7;
        }
    }
    if extents.is_empty() && size > 0 {
        extents = tree.data_extents(u64_at(&inode, 8)?)?;
    }
    extent_file(&tree.source, extents, size)
}

/// A file made of `extents` of 4 KiB blocks in `source`, `size` bytes long.
pub(crate) fn extent_file(
    source: &AssetFile,
    mut extents: Vec<Extent>,
    size: u64,
) -> Result<AssetFile> {
    extents.sort_by_key(|e| e.logical);
    let mut position = 0;
    for extent in &extents {
        require(
            extent.logical == position
                && extent.length > 0
                && extent.physical <= source.size / BLOCK,
            "Invalid or sparse APFS extent",
        )?;
        let offset = extent.physical * BLOCK;
        require(
            extent.length <= source.size - offset,
            "APFS extent exceeds image",
        )?;
        position = guest_add(position, extent.length)?;
    }
    require(size <= position, "APFS extents do not cover file")?;
    let source = source.clone();
    Ok(AssetFile::new(size, move |offset, count| {
        let mut position = offset;
        let mut result = Vec::with_capacity(count);
        for extent in &extents {
            if result.len() >= count {
                break;
            }
            if position < extent.logical || position - extent.logical >= extent.length {
                continue;
            }
            let length = ((count - result.len()) as u64)
                .min(extent.length - (position - extent.logical)) as usize;
            result
                .extend(source.read(extent.physical * BLOCK + position - extent.logical, length)?);
            position += length as u64;
        }
        Ok(result)
    }))
}

/// The arm64e slice of a universal binary, or the file itself when it is thin.
pub(crate) fn arm64e(file: AssetFile) -> Result<AssetFile> {
    let header = file.read(0, 8)?;
    if u32::from_be_bytes(header[..4].try_into().unwrap()) != 0xcafe_babe {
        return Ok(file);
    }
    let count = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
    require(
        count > 0 && count <= 64,
        "Invalid universal binary architecture count",
    )?;
    let table = file.read(8, count * 20)?;
    for arch in table.chunks_exact(20) {
        let field = |at: usize| u32::from_be_bytes(arch[at..at + 4].try_into().unwrap());
        // CPU_TYPE_ARM64, CPU_SUBTYPE_ARM64E (capability bits masked off).
        if field(0) == 0x0100_000c && field(4) & 0x00ff_ffff == 2 {
            let (offset, size) = (u64::from(field(8)), u64::from(field(12)));
            require(
                offset >= 8 + table.len() as u64 && size > 0,
                "Invalid arm64e slice",
            )?;
            return file.section(offset, size);
        }
    }
    bail!("Universal binary has no arm64e slice")
}

/// A decmpfs file whose 64 KiB blocks live in its resource fork.
struct Decmpfs {
    source: AssetFile,
    size: u64,
    method: u32,
    offsets: Vec<u32>,
    cache: DataCache,
}

impl Decmpfs {
    fn open(source: AssetFile, size: u64, method: u32) -> Result<AssetFile> {
        require(
            [8, 12, 14].contains(&method) && size > 0 && size <= 64 << 30,
            "Unsupported decmpfs encoding",
        )?;
        let count = size.div_ceil(65536) as usize;
        let table = source.read(0, (count + 1) * 4)?;
        let offsets = (0..=count)
            .map(|index| u32_at(&table, index * 4))
            .collect::<Result<Vec<_>>>()?;
        require(
            offsets[0] as usize == table.len() && u64::from(offsets[count]) == source.size,
            "Invalid decmpfs index",
        )?;
        for index in 0..count {
            require(
                offsets[index + 1] > offsets[index] && offsets[index + 1] - offsets[index] <= 65537,
                "Invalid decmpfs block range",
            )?;
        }
        let this = Arc::new(Self {
            source,
            size,
            method,
            offsets,
            cache: DataCache::new(8 << 20),
        });
        Ok(AssetFile::new(size, move |offset, count| {
            let mut position = offset;
            let mut result = Vec::with_capacity(count);
            while result.len() < count {
                let bytes = this.block((position / 65536) as usize)?;
                let inside = (position % 65536) as usize;
                let length = (count - result.len()).min(bytes.len().saturating_sub(inside));
                require(length > 0, "Incomplete decmpfs block")?;
                result.extend_from_slice(&bytes[inside..inside + length]);
                position += length as u64;
            }
            Ok(result)
        }))
    }

    fn block(&self, index: usize) -> Result<Arc<Vec<u8>>> {
        if let Some(data) = self.cache.get(index as u64) {
            return Ok(data);
        }
        let start = self.offsets[index];
        let compressed = self
            .source
            .read(u64::from(start), (self.offsets[index + 1] - start) as usize)?;
        let expected = 65536.min(self.size - index as u64 * 65536) as usize;
        let data = Arc::new(decode_block(&compressed, self.method, expected)?);
        self.cache.insert(index as u64, data.clone());
        Ok(data)
    }
}

/// One decmpfs block: stored when its first byte says so, else LZVN (8), LZFSE (12)
/// or LZBITMAP (14).
pub(crate) fn decode_block(data: &[u8], method: u32, size: usize) -> Result<Vec<u8>> {
    let Some(&first) = data.first() else {
        bail!("Empty decmpfs block")
    };
    let decoded = match method {
        8 if first == 6 => data[1..].to_vec(),
        8 => lzfse_decoded(data, size, true)?,
        12 if first != 0x62 => data[1..].to_vec(),
        12 => lzfse_decoded(data, size, false)?,
        14 if first == 0xff => data[1..].to_vec(),
        14 => lzbitmap::decode(data, size)?,
        _ => bail!("Unsupported decmpfs method"),
    };
    require(decoded.len() == size, "decmpfs block size mismatch")?;
    Ok(decoded)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes the Fletcher-64 checksum APFS expects into `block`.
    pub(crate) fn seal(block: &mut [u8]) {
        let modulus: u64 = 0xffff_ffff;
        let (mut sum, mut sum2) = (0u64, 0u64);
        for chunk in block[8..].chunks_exact(4) {
            sum = (sum + u64::from(u32::from_le_bytes(chunk.try_into().unwrap()))) % modulus;
            sum2 = (sum2 + sum) % modulus;
        }
        let first = modulus - (sum + sum2) % modulus;
        let second = modulus - (sum + first) % modulus;
        block[..8].copy_from_slice(&(first | second << 32).to_le_bytes());
    }

    /// A leaf (or index) B-tree node with variable-size records.
    pub(crate) fn tree_node(flags: u16, level: u16, records: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut block = vec![0u8; 4096];
        block[32..34].copy_from_slice(&flags.to_le_bytes());
        block[34..36].copy_from_slice(&level.to_le_bytes());
        block[36..40].copy_from_slice(&(records.len() as u32).to_le_bytes());
        let table_size = (records.len() * 8) as u16;
        block[42..44].copy_from_slice(&table_size.to_le_bytes());
        let key_base = 56 + table_size as usize;
        let value_end = 4096 - if flags & 1 == 0 { 0 } else { 40 };
        let (mut key_cursor, mut value_cursor) = (0usize, 0usize);
        for (index, (key, value)) in records.iter().enumerate() {
            value_cursor += value.len();
            let entry = 56 + index * 8;
            block[entry..entry + 2].copy_from_slice(&(key_cursor as u16).to_le_bytes());
            block[entry + 2..entry + 4].copy_from_slice(&(key.len() as u16).to_le_bytes());
            block[entry + 4..entry + 6].copy_from_slice(&(value_cursor as u16).to_le_bytes());
            block[entry + 6..entry + 8].copy_from_slice(&(value.len() as u16).to_le_bytes());
            block[key_base + key_cursor..key_base + key_cursor + key.len()].copy_from_slice(key);
            block[value_end - value_cursor..value_end - value_cursor + value.len()]
                .copy_from_slice(value);
            key_cursor += key.len();
        }
        seal(&mut block);
        block
    }

    /// A fixed-size object-map node mapping `(oid, xid)` to physical addresses.
    fn omap_node(flags: u16, entries: &[(u64, u64, u64)]) -> Vec<u8> {
        let mut block = vec![0u8; 4096];
        block[32..34].copy_from_slice(&(flags | 4).to_le_bytes());
        block[36..40].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        let table_size = (entries.len() * 4) as u16;
        block[42..44].copy_from_slice(&table_size.to_le_bytes());
        let key_base = 56 + table_size as usize;
        let value_end = 4096 - if flags & 1 == 0 { 0 } else { 40 };
        for (index, (oid, xid, address)) in entries.iter().enumerate() {
            let entry = 56 + index * 4;
            block[entry..entry + 2].copy_from_slice(&((index * 16) as u16).to_le_bytes());
            block[entry + 2..entry + 4].copy_from_slice(&(((index + 1) * 16) as u16).to_le_bytes());
            let key = key_base + index * 16;
            block[key..key + 8].copy_from_slice(&oid.to_le_bytes());
            block[key + 8..key + 16].copy_from_slice(&xid.to_le_bytes());
            let value = value_end - (index + 1) * 16;
            block[value + 8..value + 16].copy_from_slice(&address.to_le_bytes());
        }
        seal(&mut block);
        block
    }

    fn fs_key(object: u64, kind: u64, rest: &[u8]) -> Vec<u8> {
        let mut key = (object | kind << 60).to_le_bytes().to_vec();
        key.extend_from_slice(rest);
        key
    }

    fn drec(parent: u64, name: &str, child: u64) -> (Vec<u8>, Vec<u8>) {
        let mut rest = ((name.len() + 1) as u32).to_le_bytes().to_vec();
        rest.extend_from_slice(name.as_bytes());
        rest.push(0);
        let mut value = child.to_le_bytes().to_vec();
        value.extend_from_slice(&[0; 10]);
        (fs_key(parent, 9, &rest), value)
    }

    fn inode(object: u64, size: u64) -> (Vec<u8>, Vec<u8>) {
        let mut value = vec![0u8; 92];
        value[8..16].copy_from_slice(&object.to_le_bytes());
        value[84..92].copy_from_slice(&size.to_le_bytes());
        (fs_key(object, 3, &[]), value)
    }

    fn extent(object: u64, logical: u64, physical: u64, length: u64) -> (Vec<u8>, Vec<u8>) {
        let mut value = length.to_le_bytes().to_vec();
        value.extend_from_slice(&physical.to_le_bytes());
        value.extend_from_slice(&0u64.to_le_bytes());
        (fs_key(object, 8, &logical.to_le_bytes()), value)
    }

    fn xattr(object: u64, name: &str, flags: u16, data: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut rest = ((name.len() + 1) as u16).to_le_bytes().to_vec();
        rest.extend_from_slice(name.as_bytes());
        rest.push(0);
        let mut value = flags.to_le_bytes().to_vec();
        value.extend_from_slice(&(data.len() as u16).to_le_bytes());
        value.extend_from_slice(data);
        (fs_key(object, 4, &rest), value)
    }

    /// A one-volume container: `/dir/plain` (two extents) and `/dir/packed` (decmpfs, LZFSE).
    fn image(plain: &[u8], packed_plain: &[u8]) -> Vec<u8> {
        let mut blocks: Vec<Vec<u8>> = vec![vec![0u8; 4096]; 20];
        // 0: container superblock (xid 1). 1: checkpoint area with a newer copy (xid 5).
        let mut container = vec![0u8; 4096];
        container[16..24].copy_from_slice(&1u64.to_le_bytes());
        container[32..36].copy_from_slice(&0x4253_584eu32.to_le_bytes());
        container[36..40].copy_from_slice(&4096u32.to_le_bytes());
        container[104..108].copy_from_slice(&1u32.to_le_bytes());
        container[112..120].copy_from_slice(&1u64.to_le_bytes());
        container[160..168].copy_from_slice(&3u64.to_le_bytes());
        container[184..192].copy_from_slice(&1026u64.to_le_bytes());
        let mut latest = container.clone();
        container[160..168].copy_from_slice(&99u64.to_le_bytes());
        seal(&mut container);
        latest[16..24].copy_from_slice(&5u64.to_le_bytes());
        seal(&mut latest);
        blocks[0] = container;
        blocks[1] = latest;
        // 3: container omap (tree at 4). 4: volume 1026 -> block 5.
        let mut omap = vec![0u8; 4096];
        omap[48..56].copy_from_slice(&4u64.to_le_bytes());
        seal(&mut omap);
        blocks[3] = omap.clone();
        blocks[4] = omap_node(1, &[(1026, 5, 5)]);
        // 5: volume superblock: omap at 6, root tree oid 1028.
        let mut volume = vec![0u8; 4096];
        volume[32..36].copy_from_slice(&0x4253_5041u32.to_le_bytes());
        volume[128..136].copy_from_slice(&6u64.to_le_bytes());
        volume[136..144].copy_from_slice(&1028u64.to_le_bytes());
        seal(&mut volume);
        blocks[5] = volume;
        let mut volume_omap = vec![0u8; 4096];
        volume_omap[16..24].copy_from_slice(&9u64.to_le_bytes());
        volume_omap[48..56].copy_from_slice(&7u64.to_le_bytes());
        seal(&mut volume_omap);
        blocks[6] = volume_omap;
        // 7: volume omap tree: root index node 1028 -> 8, leaf 1029 -> 9 (an older xid
        // for 1029 is shadowed).
        blocks[7] = omap_node(1, &[(1028, 2, 8), (1029, 1, 12), (1029, 3, 9)]);
        // 8: filesystem index node, both children under 1029.
        let index_value = |oid: u64| oid.to_le_bytes().to_vec();
        blocks[8] = tree_node(1, 1, &[(fs_key(1, 0, &[]), index_value(1029))]);
        // 9: filesystem leaf.
        let fork_size = {
            let compressed = {
                let mut out = vec![];
                lzfse_rust::encode_bytes(packed_plain, &mut out).unwrap();
                out
            };
            let mut fork = 8u32.to_le_bytes().to_vec();
            fork.extend_from_slice(&((8 + compressed.len()) as u32).to_le_bytes());
            fork.extend_from_slice(&compressed);
            let size = fork.len() as u64;
            fork.resize(4096, 0);
            blocks[13] = fork;
            size
        };
        let mut cmpf = 0x636d_7066u32.to_le_bytes().to_vec();
        cmpf.extend_from_slice(&12u32.to_le_bytes());
        cmpf.extend_from_slice(&(packed_plain.len() as u64).to_le_bytes());
        let mut stream = 30u64.to_le_bytes().to_vec();
        stream.extend_from_slice(&fork_size.to_le_bytes());
        blocks[8 + 2] = vec![0u8; 4096];
        blocks[9] = tree_node(
            1,
            0,
            &[
                drec(2, "dir", 16),
                inode(16, 0),
                drec(16, "packed", 18),
                drec(16, "plain", 17),
                inode(17, plain.len() as u64),
                extent(17, 0, 14, 4096),
                extent(17, 4096, 15, 4096),
                inode(18, 0),
                xattr(18, "com.apple.ResourceFork", 1, &stream),
                xattr(18, "com.apple.decmpfs", 2, &cmpf),
                extent(30, 0, 13, 4096),
            ],
        );
        let mut data = plain.to_vec();
        data.resize(8192, 0);
        blocks[14] = data[..4096].to_vec();
        blocks[15] = data[4096..].to_vec();
        blocks.concat()
    }

    #[test]
    fn finds_files_through_the_object_map_and_filesystem_tree() {
        let plain: Vec<u8> = (0..5000u32).map(|i| i as u8).collect();
        let packed: Vec<u8> = b"decmpfs ".repeat(1000);
        let tree = ApfsTree::open(AssetFile::memory(image(&plain, &packed))).unwrap();
        let file = open_file("/dir/plain", &tree).unwrap();
        assert_eq!(file.size, 5000);
        assert_eq!(file.read(0, 5000).unwrap(), plain);
        assert_eq!(file.read(4090, 10).unwrap(), &plain[4090..4100]);
        let file = open_file("/dir/packed", &tree).unwrap();
        assert_eq!(file.read(0, packed.len()).unwrap(), packed);
        let error = open_file("/dir/missing", &tree).err().unwrap();
        assert!(error.to_string().contains("missing"), "{error}");
    }

    #[test]
    fn checksums_and_node_tables_are_checked() {
        let mut block = tree_node(0, 0, &[(vec![1; 8], vec![2; 4])]);
        assert!(checksum(&block));
        let parsed = node(&block).unwrap();
        assert_eq!(parsed.records[0].key, vec![1; 8]);
        assert_eq!(parsed.records[0].value, vec![2; 4]);
        block[100] ^= 1;
        assert!(!checksum(&block));
        let mut bad = tree_node(0, 0, &[(vec![1; 8], vec![2; 4])]);
        bad[36..40].copy_from_slice(&2000u32.to_le_bytes());
        assert!(node(&bad).is_err());
    }

    #[test]
    fn picks_the_arm64e_slice_of_a_universal_binary() {
        let mut fat = vec![];
        fat.extend_from_slice(&0xcafe_babeu32.to_be_bytes());
        fat.extend_from_slice(&2u32.to_be_bytes());
        for (subtype, offset) in [(0u32, 48u32), (0x8000_0002, 52)] {
            for field in [0x0100_000c, subtype, offset, 4, 0] {
                fat.extend_from_slice(&u32::to_be_bytes(field));
            }
        }
        fat.extend_from_slice(b"arm6arme");
        let slice = arm64e(AssetFile::memory(fat)).unwrap();
        assert_eq!(slice.read(0, 4).unwrap(), b"arme");
        let thin = arm64e(AssetFile::memory(vec![0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0])).unwrap();
        assert_eq!(thin.size, 8);
    }

    #[test]
    fn decodes_stored_and_compressed_decmpfs_blocks() {
        assert_eq!(decode_block(&[6, 1, 2], 8, 2).unwrap(), [1, 2]);
        assert_eq!(decode_block(&[0xcc, 1, 2], 12, 2).unwrap(), [1, 2]);
        assert_eq!(decode_block(&[0xff, 1, 2], 14, 2).unwrap(), [1, 2]);
        assert!(decode_block(&[6, 1, 2], 8, 3).is_err());
        assert!(decode_block(&[], 8, 1).is_err());
        assert!(decode_block(&[1], 9, 1).is_err());
    }
}
