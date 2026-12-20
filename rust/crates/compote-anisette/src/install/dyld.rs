//! AppleMediaServices out of the dyld shared cache (swift-anisette's `DyldAsset`).
//! Subcaches, image segments, slide tables and symbols are discovered from the
//! cache headers; only the selected image's pages are read.

use std::collections::HashSet;

use crate::bytes::{c_string, slice, u32_at, u64_at};
use crate::error::{Error, Result, bail, guest_add, guest_align, require};

use super::apfs::{ApfsTree, open_file};
use super::extract::{
    self, Image, LC_DYLD_EXPORTS_TRIE, LC_DYLD_INFO, LC_DYLD_INFO_ONLY, LC_SYMTAB, Region,
};
use super::file::AssetFile;

pub(crate) const PATH: &str = "/System/Library/dyld/dyld_shared_cache_arm64e";
pub(crate) const IMAGE: &str =
    "/System/Library/PrivateFrameworks/AppleMediaServices.framework/Versions/A/AppleMediaServices";

#[derive(Clone)]
pub(crate) struct Mapping {
    pub file: AssetFile,
    pub address: u64,
    pub size: u64,
    pub offset: u64,
    pub slide_offset: u64,
    pub slide_size: u64,
}

#[derive(Default)]
pub(crate) struct DyldCache {
    pub mappings: Vec<Mapping>,
}

impl DyldCache {
    /// Extracts `IMAGE` from the shared cache in `tree`.
    pub fn extract(tree: &ApfsTree) -> Result<Vec<u8>> {
        let mut cache = Self::default();
        let primary = open_file(PATH, tree)?;
        let header = cache.add(&primary)?;
        let offset = u64::from(u32_at(&header, 392)?);
        let count = u32_at(&header, 396)? as usize;
        require(count <= 128, "Too many dyld subcaches")?;
        let entries = primary.read(offset, count * 56)?;
        for index in 0..count {
            let item = index * 56;
            let suffix = c_string(&entries, item + 24, item + 56)?;
            require(
                !suffix.is_empty() && !suffix.contains('/') && !suffix.contains('\\'),
                "Invalid dyld subcache suffix",
            )?;
            let file = open_file(&format!("{PATH}{suffix}"), tree)?;
            let member = cache.add(&file)?;
            require(
                slice(&member, 88, 16)? == slice(&entries, item, 16)?,
                "Dyld subcache UUID mismatch",
            )?;
        }
        cache.image(&primary, &header, IMAGE)
    }

    /// Reads a cache file's header and records its mappings.
    pub fn add(&mut self, file: &AssetFile) -> Result<Vec<u8>> {
        let header = file.read(0, 568)?;
        require(
            c_string(&header, 0, 16)? == "dyld_v1  arm64e",
            "Unsupported dyld cache format",
        )?;
        let offset = u64::from(u32_at(&header, 312)?);
        let count = u32_at(&header, 316)? as usize;
        require(count > 0 && count <= 64, "Invalid dyld mapping count")?;
        let table = file.read(offset, count * 56)?;
        for index in 0..count {
            let item = index * 56;
            let address = u64_at(&table, item)?;
            let size = u64_at(&table, item + 8)?;
            let offset = u64_at(&table, item + 16)?;
            let slide_offset = u64_at(&table, item + 24)?;
            let slide_size = u64_at(&table, item + 32)?;
            require(
                size > 0
                    && size <= u64::MAX - address
                    && offset <= file.size
                    && size <= file.size - offset
                    && slide_offset <= file.size
                    && slide_size <= file.size - slide_offset,
                "Invalid dyld mapping",
            )?;
            require(
                !self
                    .mappings
                    .iter()
                    .any(|m| address < m.address + m.size && m.address < address + size),
                "Overlapping dyld cache mappings",
            )?;
            self.mappings.push(Mapping {
                file: file.clone(),
                address,
                size,
                offset,
                slide_offset,
                slide_size,
            });
        }
        Ok(header)
    }

    pub fn mapping(&self, address: u64) -> Result<&Mapping> {
        self.mappings
            .iter()
            .find(|m| address >= m.address && address - m.address < m.size)
            .ok_or_else(|| Error::new("Address outside dyld shared cache"))
    }

    fn find_image(file: &AssetFile, header: &[u8], path: &str) -> Result<u64> {
        let offset = u64::from(u32_at(header, 448)?);
        let count = u32_at(header, 452)? as usize;
        require(count > 0 && count <= 100_000, "Invalid dyld image table")?;
        let table = file.read(offset, count * 32)?;
        for index in 0..count {
            let path_offset = u64::from(u32_at(&table, index * 32 + 24)?);
            require(path_offset < file.size, "Invalid dyld image path offset")?;
            let name = file.read(path_offset, 4096.min(file.size - path_offset) as usize)?;
            if c_string(&name, 0, name.len())? == path {
                return u64_at(&table, index * 32);
            }
        }
        bail!("AppleMediaServices missing from dyld cache")
    }

    /// The image at `path` as a standalone Mach-O.
    pub fn image(&self, primary: &AssetFile, header: &[u8], path: &str) -> Result<Vec<u8>> {
        let image_address = Self::find_image(primary, header, path)?;
        let image_mapping = self.mapping(image_address)?;
        let image_offset = image_mapping.offset + image_address - image_mapping.address;
        let first = image_mapping.file.read(image_offset, 32)?;
        let commands = u32_at(&first, 20)? as usize;
        require(
            commands <= 4 << 20,
            "Dyld Mach-O load commands exceed limit",
        )?;
        let image_header = image_mapping.file.read(image_offset, 32 + commands)?;
        let image = Image::parse(&image_header, false)?;
        let linkedit = image
            .segments
            .iter()
            .find(|s| s.name == "__LINKEDIT")
            .ok_or_else(|| Error::new("Shared-cache image has no linkedit segment"))?;
        let link_file = self.mapping(linkedit.address)?.file.clone();
        let (mut segments, mut slides) = (vec![], vec![]);
        let mut slide_addresses = HashSet::new();
        for segment in image
            .segments
            .iter()
            .filter(|s| s.name != "__LINKEDIT" && s.length > 0)
        {
            let mapping = self.mapping(segment.address)?;
            let start = segment.address & !16383;
            let end = guest_align(guest_add(segment.address, segment.length as u64)?, 16384)?;
            require(
                start >= mapping.address && end - mapping.address <= mapping.size,
                "Dyld segment exceeds mapping",
            )?;
            let data = mapping.file.read(
                mapping.offset + start - mapping.address,
                (end - start) as usize,
            )?;
            segments.push(Region {
                address: start,
                data,
            });
            if mapping.slide_size > 0 && slide_addresses.insert(mapping.address) {
                require(
                    mapping.slide_size <= 16 << 20,
                    "Dyld slide table exceeds limit",
                )?;
                slides.push(Region {
                    address: mapping.address,
                    data: mapping
                        .file
                        .read(mapping.slide_offset, mapping.slide_size as usize)?,
                });
            }
        }
        let (symbols, strings) = symbols(&image, &link_file)?;
        let mut exports = vec![];
        for command in &image.commands {
            let location = match command.kind {
                LC_DYLD_EXPORTS_TRIE => command.offset + 8,
                LC_DYLD_INFO | LC_DYLD_INFO_ONLY => command.offset + 40,
                _ => continue,
            };
            let offset = u64::from(u32_at(&image_header, location)?);
            let length = u32_at(&image_header, location + 4)? as usize;
            require(length <= 16 << 20, "Dyld export table exceeds limit")?;
            if length > 0 {
                exports = link_file.read(offset, length)?;
            }
        }
        extract::dyld(
            &image_header,
            segments,
            &exports,
            &slides,
            &symbols,
            &strings,
        )
    }
}

/// The image's symbol table and the string-table windows its names fall in.
fn symbols(image: &Image, file: &AssetFile) -> Result<(Vec<u8>, Vec<Region>)> {
    let command = image
        .commands
        .iter()
        .find(|c| c.kind == LC_SYMTAB)
        .ok_or_else(|| Error::new("Dyld image has no symbols"))?;
    let offset = u64::from(u32_at(&image.data, command.offset + 8)?);
    let count = u32_at(&image.data, command.offset + 12)? as usize;
    let string_offset = u64::from(u32_at(&image.data, command.offset + 16)?);
    let string_size = u64::from(u32_at(&image.data, command.offset + 20)?);
    require(
        count <= 1 << 20 && string_offset <= file.size && string_size <= file.size - string_offset,
        "Invalid dyld symbol table",
    )?;
    let symbols = file.read(offset, count * 16)?;
    let mut names: Vec<u64> = (0..count)
        .map(|i| u32_at(&symbols, i * 16).map(u64::from))
        .collect::<Result<_>>()?;
    names.sort_unstable();
    names.dedup();
    let mut regions = vec![];
    let (mut start, mut end) = (0u64, 0u64);
    for name in names {
        require(name < string_size, "Invalid dyld symbol string offset")?;
        if name >= end {
            if end > start {
                regions.push(Region {
                    address: start,
                    data: file.read(string_offset + start, (end - start) as usize)?,
                });
            }
            start = name;
            end = name;
        }
        end = string_size.min(end.max(name + 4096));
    }
    if end > start {
        regions.push(Region {
            address: start,
            data: file.read(string_offset + start, (end - start) as usize)?,
        });
    }
    Ok((symbols, regions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::extract::tests::header as macho_header;

    /// A single-file cache: one mapping at 0x1_8000_0000 covering the file, one image.
    fn cache(path: &str, image: &[u8]) -> Vec<u8> {
        let mut data = vec![0u8; 0x20000];
        data[..15].copy_from_slice(b"dyld_v1  arm64e");
        data[312..316].copy_from_slice(&0x300u32.to_le_bytes());
        data[316..320].copy_from_slice(&1u32.to_le_bytes());
        data[448..452].copy_from_slice(&0x400u32.to_le_bytes());
        data[452..456].copy_from_slice(&2u32.to_le_bytes());
        let base = 0x1_8000_0000u64;
        data[0x300..0x308].copy_from_slice(&base.to_le_bytes());
        data[0x308..0x310].copy_from_slice(&0x20000u64.to_le_bytes());
        // Images: an unrelated one, then ours at base + 0x4000.
        for (index, (address, name_at)) in [(base + 0x8000, 0x500u32), (base + 0x4000, 0x600)]
            .iter()
            .enumerate()
        {
            let at = 0x400 + index * 32;
            data[at..at + 8].copy_from_slice(&address.to_le_bytes());
            data[at + 24..at + 28].copy_from_slice(&name_at.to_le_bytes());
        }
        data[0x500..0x505].copy_from_slice(b"/usr\0");
        data[0x600..0x600 + path.len()].copy_from_slice(path.as_bytes());
        data[0x4000..0x4000 + image.len()].copy_from_slice(image);
        data
    }

    #[test]
    fn finds_an_image_and_rebuilds_it_from_its_mappings() {
        let base = 0x1_8000_0000u64;
        let mut symtab = vec![0u8; 24];
        symtab[..4].copy_from_slice(&LC_SYMTAB.to_le_bytes());
        symtab[4..8].copy_from_slice(&24u32.to_le_bytes());
        symtab[8..12].copy_from_slice(&0x10000u32.to_le_bytes());
        symtab[12..16].copy_from_slice(&1u32.to_le_bytes());
        symtab[16..20].copy_from_slice(&0x11000u32.to_le_bytes());
        symtab[20..24].copy_from_slice(&0x100u32.to_le_bytes());
        let image = macho_header(
            &[
                ("__TEXT", base + 0x4000, 0x4000, 0x4000, 0x4000),
                ("__LINKEDIT", base + 0x10000, 0x10000, 0x10000, 0x1100),
            ],
            &[symtab],
        );
        let mut data = cache(IMAGE, &image);
        data[0x10000..0x10004].copy_from_slice(&1u32.to_le_bytes());
        data[0x10004] = 0xf;
        data[0x10008..0x10010].copy_from_slice(&(base + 0x4100).to_le_bytes());
        data[0x11001..0x11007].copy_from_slice(b"_main\0");
        data[0x4100] = 0x77;
        let file = AssetFile::memory(data);
        let mut cache = DyldCache::default();
        let header = cache.add(&file).unwrap();
        assert!(cache.mapping(base + 0x1ffff).is_ok());
        assert!(cache.mapping(base + 0x20000).is_err());
        let output = cache.image(&file, &header, IMAGE).unwrap();
        assert_eq!(output[0x100], 0x77);
        let parsed = Image::parse(&output, true).unwrap();
        let symbols = parsed.symbols(None).unwrap();
        assert_eq!(symbols[0].name, "_main");
        assert_eq!(symbols[0].value, base + 0x4100);
        let error = cache.image(&file, &header, "/missing").unwrap_err();
        assert!(error.to_string().contains("missing"), "{error}");
    }

    #[test]
    fn refuses_overlapping_mappings_and_foreign_caches() {
        let file = AssetFile::memory(cache(IMAGE, &[]));
        let mut cache = DyldCache::default();
        cache.add(&file).unwrap();
        let error = cache.add(&file).unwrap_err();
        assert!(error.to_string().contains("Overlapping"), "{error}");
        let mut other = vec![0u8; 0x1000];
        other[..15].copy_from_slice(b"dyld_v1   arm64");
        assert!(DyldCache::default().add(&AssetFile::memory(other)).is_err());
    }
}
