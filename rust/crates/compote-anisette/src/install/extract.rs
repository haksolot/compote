//! Builds standalone Mach-O files from downloaded bytes (swift-anisette's
//! `MachOExtraction`): an image out of the dyld shared cache, and FairPlayIOKit out of
//! the kernel collection. Headers and link-edit contents are interpreted here rather
//! than shipped as literal patches.

use std::collections::{HashMap, HashSet};

use crate::bytes::{c_string, check_range, put_u64, slice, u32_at, u64_at};
use crate::error::{Error, Result, bail, guest_add, guest_align, require};

pub(crate) const LC_SYMTAB: u32 = 0x2;
pub(crate) const LC_DYSYMTAB: u32 = 0xb;
pub(crate) const LC_SEGMENT_64: u32 = 0x19;
pub(crate) const LC_CODE_SIGNATURE: u32 = 0x1d;
pub(crate) const LC_SEGMENT_SPLIT_INFO: u32 = 0x1e;
pub(crate) const LC_DYLD_INFO: u32 = 0x22;
pub(crate) const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
pub(crate) const LC_FUNCTION_STARTS: u32 = 0x26;
pub(crate) const LC_DATA_IN_CODE: u32 = 0x29;
pub(crate) const LC_DYLIB_CODE_SIGN_DRS: u32 = 0x2b;
pub(crate) const LC_LINKER_OPTIMIZATION_HINT: u32 = 0x2e;
pub(crate) const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
pub(crate) const LC_DYLD_CHAINED_FIXUPS: u32 = 0x8000_0034;
pub(crate) const LC_FILESET_ENTRY: u32 = 0x8000_0035;

#[derive(Debug, Clone)]
pub(crate) struct Command {
    pub kind: u32,
    pub offset: usize,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct Segment {
    pub name: String,
    pub address: u64,
    pub size: u64,
    pub offset: usize,
    pub length: usize,
    pub command: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Symbol {
    pub name: String,
    pub kind: u8,
    pub section: u8,
    pub description: u16,
    pub value: u64,
}

/// A downloaded region: `data` as it sits at `address`.
pub(crate) struct Region {
    pub address: u64,
    pub data: Vec<u8>,
}

/// The header view this extraction needs. Unlike the runtime's Mach-O reader, it
/// can describe a header whose segments are not in the same buffer.
pub(crate) struct Image {
    pub data: Vec<u8>,
    pub commands: Vec<Command>,
    pub segments: Vec<Segment>,
}

impl Image {
    pub fn parse(input: &[u8], validate_file_ranges: bool) -> Result<Self> {
        let data = input.to_vec();
        check_range(&data, 0, 32)?;
        require(
            u32_at(&data, 0)? == 0xfeed_facf && u32_at(&data, 4)? == 0x0100_000c,
            "Expected ARM64 Mach-O",
        )?;
        let count = u32_at(&data, 16)? as usize;
        let length = u32_at(&data, 20)? as usize;
        require(
            count > 0 && count <= 4096 && length <= 4 << 20,
            "Invalid Mach-O command table",
        )?;
        check_range(&data, 32, length)?;
        let (mut commands, mut segments) = (vec![], vec![]);
        let mut offset = 32;
        for _ in 0..count {
            let kind = u32_at(&data, offset)?;
            let size = u32_at(&data, offset + 4)? as usize;
            require(
                size >= 8
                    && size.is_multiple_of(8)
                    && size <= 32 + length
                    && offset <= 32 + length - size,
                "Invalid Mach-O load command",
            )?;
            commands.push(Command { kind, offset, size });
            if kind == LC_SEGMENT_64 {
                require(size >= 72, "Truncated Mach-O segment")?;
                let raw_name = slice(&data, offset + 8, 16)?;
                let end = raw_name.iter().position(|&b| b == 0).unwrap_or(16);
                let name = String::from_utf8_lossy(&raw_name[..end]).into_owned();
                let vmaddr = u64_at(&data, offset + 24)?;
                let vmsize = u64_at(&data, offset + 32)?;
                let fileoff = u64_at(&data, offset + 40)?;
                let filesize = u64_at(&data, offset + 48)?;
                let nsects = u32_at(&data, offset + 64)? as usize;
                require(nsects <= (size - 72) / 80, "Invalid Mach-O section count")?;
                require(
                    fileoff <= isize::MAX as u64 && filesize <= isize::MAX as u64,
                    "Mach-O file offset exceeds host range",
                )?;
                if name != "__PAGEZERO" {
                    require(filesize <= vmsize, "Invalid Mach-O memory span")?;
                    guest_add(vmaddr, vmsize)?;
                    if validate_file_ranges {
                        require(
                            vmsize <= 1 << 30 && filesize <= 256 << 20,
                            "Mach-O segment exceeds limit",
                        )?;
                        check_range(&data, fileoff as usize, filesize as usize)?;
                    }
                }
                segments.push(Segment {
                    name,
                    address: vmaddr,
                    size: vmsize,
                    offset: fileoff as usize,
                    length: filesize as usize,
                    command: offset,
                });
            }
            offset += size;
        }
        require(
            offset == 32 + length,
            "Mach-O command count does not match its size",
        )?;
        require(
            segments.iter().any(|s| s.name == "__TEXT"),
            "Mach-O has no __TEXT",
        )?;
        Ok(Self {
            data,
            commands,
            segments,
        })
    }

    /// The symbol table, its offsets read in `backing` (the whole file) or the header.
    pub fn symbols(&self, backing: Option<&[u8]>) -> Result<Vec<Symbol>> {
        let Some(command) = self.commands.iter().find(|c| c.kind == LC_SYMTAB) else {
            return Ok(vec![]);
        };
        require(command.size >= 24, "Truncated Mach-O command")?;
        let at = command.offset;
        let symoff = u32_at(&self.data, at + 8)? as usize;
        let nsyms = u32_at(&self.data, at + 12)? as usize;
        let stroff = u32_at(&self.data, at + 16)? as usize;
        let strsize = u32_at(&self.data, at + 20)? as usize;
        let bytes = backing.unwrap_or(&self.data);
        require(nsyms <= 1 << 20, "Mach-O symbol count exceeds limit")?;
        check_range(bytes, stroff, strsize)?;
        let encoded = slice(bytes, symoff, nsyms * 16)?;
        decode_symbols(encoded, |strx| {
            require(
                (strx as usize) < strsize,
                "Mach-O symbol string exceeds table",
            )?;
            c_string(bytes, stroff + strx as usize, stroff + strsize)
        })
    }
}

pub(crate) fn decode_symbols(
    data: &[u8],
    mut name: impl FnMut(u32) -> Result<String>,
) -> Result<Vec<Symbol>> {
    require(
        data.len().is_multiple_of(16) && data.len() / 16 <= 1 << 20,
        "Invalid Mach-O symbol table",
    )?;
    data.chunks_exact(16)
        .map(|entry| {
            Ok(Symbol {
                name: name(u32_at(entry, 0)?)?,
                kind: entry[4],
                section: entry[5],
                description: u16::from_le_bytes([entry[6], entry[7]]),
                value: u64_at(entry, 8)?,
            })
        })
        .collect()
}

/// A shared-cache image as a standalone file: its segments (whole pages, slid
/// pointers resolved), its symbols and its export trie.
pub(crate) fn dyld(
    header: &[u8],
    segments: Vec<Region>,
    exports: &[u8],
    slides: &[Region],
    symbols: &[u8],
    strings: &[Region],
) -> Result<Vec<u8>> {
    let image = Image::parse(header, false)?;
    let layout: Vec<&Segment> = image
        .segments
        .iter()
        .filter(|s| s.name != "__LINKEDIT" && s.length > 0)
        .collect();
    require(
        layout.len() == segments.len(),
        "Shared-cache segment count changed",
    )?;
    let mut bytes: HashMap<String, Vec<u8>> = HashMap::new();
    let mut pages = vec![];
    for (segment, original) in layout.iter().zip(segments) {
        require(
            segment.address >= original.address,
            "Shared-cache segment precedes downloaded pages",
        )?;
        check_range(
            &original.data,
            (segment.address - original.address) as usize,
            segment.length,
        )?;
        pages.push(Segment {
            name: segment.name.clone(),
            address: original.address,
            size: original.data.len() as u64,
            offset: 0,
            length: original.data.len(),
            command: 0,
        });
        bytes.insert(segment.name.clone(), original.data);
    }
    for slide in slides {
        apply_slide(slide, &pages, &mut bytes)?;
    }
    for (segment, page) in layout.iter().zip(&pages) {
        let data = &bytes[&segment.name];
        let trimmed = slice(
            data,
            (segment.address - page.address) as usize,
            segment.length,
        )?
        .to_vec();
        bytes.insert(segment.name.clone(), trimmed);
    }
    let symbols = decode_symbols(symbols, |offset| {
        let start = u64::from(offset);
        let source = strings
            .iter()
            .find(|r| start >= r.address && start - r.address < r.data.len() as u64)
            .ok_or_else(|| Error::new("Missing downloaded symbol string"))?;
        let location = (start - source.address) as usize;
        let mut name = c_string(
            &source.data,
            location,
            source.data.len().min(location + 4096),
        )?;
        if name.starts_with('_') && name.contains('.') {
            name.remove(0);
        }
        Ok(name)
    })?;
    normalize(&image, &bytes, &symbols, exports)
}

/// FairPlayIOKit out of the kernel collection, its undefined symbols resolved
/// against the other fileset members.
pub(crate) fn kernel(collection: &[u8]) -> Result<Vec<u8>> {
    let outer = Image::parse(collection, true)?;
    let mut members = vec![];
    let mut selected = None;
    for command in outer.commands.iter().filter(|c| c.kind == LC_FILESET_ENTRY) {
        require(command.size >= 32, "Truncated kernel fileset entry")?;
        let fileoff = u64_at(collection, command.offset + 16)?;
        let name_offset = u32_at(collection, command.offset + 24)? as usize;
        require(
            name_offset >= 32 && name_offset < command.size,
            "Invalid fileset name",
        )?;
        let name = c_string(
            collection,
            command.offset + name_offset,
            command.offset + command.size,
        )?;
        require(
            fileoff <= isize::MAX as u64,
            "Kernel fileset offset exceeds host range",
        )?;
        let member = Image::parse(&member_header(collection, fileoff as usize)?, false)?;
        if name == "com.apple.driver.FairPlayIOKit" {
            selected = Some(members.len());
        }
        members.push(member);
    }
    let Some(selected) = selected else {
        bail!("Kernel collection has no FairPlayIOKit")
    };
    let image = &members[selected];
    let mut symbols = image.symbols(Some(collection))?;
    let undefined: HashSet<String> = symbols
        .iter()
        .filter(|s| s.kind & 0x0e == 0 && !s.name.is_empty())
        .map(|s| s.name.clone())
        .collect();
    let mut resolved: HashMap<String, Symbol> = HashMap::new();
    for member in &members {
        for symbol in member.symbols(Some(collection))? {
            if undefined.contains(&symbol.name)
                && symbol.kind & 1 != 0
                && symbol.kind & 0x0e != 0
                && symbol.value != 0
            {
                resolved.insert(symbol.name.clone(), symbol);
            }
        }
    }
    let originals = symbols.clone();
    for symbol in originals.iter().filter(|s| undefined.contains(&s.name)) {
        if let Some(definition) = resolved.get(&symbol.name) {
            symbols.push(Symbol {
                name: symbol.name.clone(),
                kind: 3,
                section: 0,
                description: symbol.description,
                value: definition.value,
            });
        }
    }
    let mut bytes = HashMap::new();
    for segment in image
        .segments
        .iter()
        .filter(|s| s.name != "__LINKEDIT" && s.length > 0)
    {
        bytes.insert(
            segment.name.clone(),
            slice(collection, segment.offset, segment.length)?.to_vec(),
        );
    }
    normalize(image, &bytes, &symbols, &[])
}

fn member_header(data: &[u8], offset: usize) -> Result<Vec<u8>> {
    check_range(data, offset, 32)?;
    let size = u32_at(data, offset + 20)? as usize;
    require(size <= 4 << 20, "Kernel command table exceeds limit")?;
    Ok(slice(data, offset, 32 + size)?.to_vec())
}

/// Resolves dyld slide info version 5 (`dyld_cache_slide_info5`) in the downloaded pages.
fn apply_slide(
    slide: &Region,
    segments: &[Segment],
    bytes: &mut HashMap<String, Vec<u8>>,
) -> Result<()> {
    let data = &slide.data;
    require(u32_at(data, 0)? == 5, "Unsupported dyld slide version")?;
    let size = u64::from(u32_at(data, 4)?);
    let count = u32_at(data, 8)? as u64;
    let value_add = u64_at(data, 16)?;
    require(
        (4096..=65536).contains(&size),
        "Invalid dyld slide page size",
    )?;
    check_range(data, 24, count as usize * 2)?;
    for segment in segments {
        if segment.address < slide.address || segment.length < 8 {
            continue;
        }
        let start_page = (segment.address - slide.address) / size;
        if start_page >= count {
            continue;
        }
        let end = guest_add(segment.address, segment.length as u64)?;
        let end_page = count.min((end - slide.address).div_ceil(size));
        let buffer = bytes
            .get_mut(&segment.name)
            .ok_or_else(|| Error::new("Missing extracted segment"))?;
        for page in start_page..end_page {
            let start =
                u16::from_le_bytes([data[24 + page as usize * 2], data[25 + page as usize * 2]]);
            if start == 0xffff {
                continue;
            }
            let mut offset = u64::from(start);
            loop {
                require(offset <= size - 8, "Dyld slide chain leaves page")?;
                let address = guest_add(slide.address, page * size + offset)?;
                // The downloaded segment covers the complete pages used by this image.
                require(
                    address >= segment.address
                        && address - segment.address <= (segment.length - 8) as u64,
                    "Dyld slide pointer has no downloaded backing",
                )?;
                let index = (address - segment.address) as usize;
                let raw = u64_at(buffer, index)?;
                let value = if raw == 0 {
                    0
                } else {
                    guest_add(value_add, unpacked_target(raw))?
                };
                put_u64(buffer, index, value)?;
                let next = (raw >> 52) & 0x7ff;
                if next == 0 {
                    break;
                }
                offset += next * 8;
            }
        }
    }
    Ok(())
}

/// `dyld_cache_slide_pointer5`: a 34-bit runtime offset; plain pointers carry their
/// top byte in bits 34..42, authenticated ones (bit 63) a diversity there instead.
pub(crate) fn unpacked_target(raw: u64) -> u64 {
    let offset = raw & 0x3_ffff_ffff;
    if raw >> 63 != 0 {
        offset
    } else {
        ((raw >> 34) & 0xff) << 56 | offset
    }
}

/// Lays the segments out back to back, rebuilds `__LINKEDIT` from `symbols` and
/// `exports`, and clears the link-edit data that no longer applies.
fn normalize(
    image: &Image,
    segments: &HashMap<String, Vec<u8>>,
    symbols: &[Symbol],
    exports: &[u8],
) -> Result<Vec<u8>> {
    let mut header = image.data.clone();
    let flags = u32_at(&header, 24)? & 0x7fff_ffff;
    header[24..28].copy_from_slice(&flags.to_le_bytes());
    let mut offsets: HashMap<String, usize> = HashMap::new();
    let mut total = 0usize;
    for segment in image.segments.iter().filter(|s| s.name != "__LINKEDIT") {
        offsets.insert(segment.name.clone(), total);
        total += guest_align(segment.length as u64, 16384)? as usize;
    }
    require(total <= 256 << 20, "Extracted Mach-O exceeds limit")?;
    let link_offset = total;
    let mut nlists = vec![];
    let mut strings = vec![0u8];
    for symbol in symbols {
        require(
            strings.len() + symbol.name.len() < 64 << 20,
            "Extracted symbol strings exceed limit",
        )?;
        nlists.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        nlists.extend_from_slice(&[symbol.kind, symbol.section]);
        nlists.extend_from_slice(&symbol.description.to_le_bytes());
        nlists.extend_from_slice(&symbol.value.to_le_bytes());
        strings.extend_from_slice(symbol.name.as_bytes());
        strings.push(0);
    }
    let string_offset = link_offset + nlists.len();
    let export_offset = string_offset + strings.len();
    let mut linkedit = nlists;
    linkedit.extend_from_slice(&strings);
    linkedit.extend_from_slice(exports);
    offsets.insert("__LINKEDIT".into(), link_offset);
    let put32 = |header: &mut Vec<u8>, at: usize, value: u32| -> Result<()> {
        check_range(header, at, 4)?;
        header[at..at + 4].copy_from_slice(&value.to_le_bytes());
        Ok(())
    };
    let zero = |header: &mut Vec<u8>, from: usize, to: usize| -> Result<()> {
        check_range(header, from, to - from)?;
        header[from..to].fill(0);
        Ok(())
    };
    for command in &image.commands {
        let item = command.offset;
        match command.kind {
            LC_SEGMENT_64 => {
                let segment = image
                    .segments
                    .iter()
                    .find(|s| s.command == item)
                    .ok_or_else(|| Error::new("Missing extracted segment"))?;
                let offset = *offsets
                    .get(&segment.name)
                    .ok_or_else(|| Error::new("Missing extracted segment"))?;
                put_u64(&mut header, item + 40, offset as u64)?;
                if segment.name == "__LINKEDIT" {
                    put_u64(&mut header, item + 48, linkedit.len() as u64)?;
                    put_u64(
                        &mut header,
                        item + 32,
                        guest_align(linkedit.len() as u64, 16384)?,
                    )?;
                }
                let count = u32_at(&header, item + 64)? as usize;
                for index in 0..count {
                    let section = item + 72 + index * 80;
                    let address = u64_at(&header, section + 32)?;
                    let flags = u32_at(&header, section + 64)?;
                    let zero_fill = [1, 0xc, 0x12].contains(&(flags & 255));
                    require(
                        zero_fill
                            || (address >= segment.address
                                && address - segment.address <= segment.size),
                        "Section exceeds segment",
                    )?;
                    let file_offset = if zero_fill {
                        0
                    } else {
                        (offset + (address - segment.address) as usize) as u32
                    };
                    put32(&mut header, section + 48, file_offset)?;
                    put32(&mut header, section + 56, 0)?;
                    put32(&mut header, section + 60, 0)?;
                }
            }
            LC_SYMTAB => {
                require(command.size >= 24, "Truncated symbol command")?;
                put32(&mut header, item + 8, link_offset as u32)?;
                put32(&mut header, item + 12, symbols.len() as u32)?;
                put32(&mut header, item + 16, string_offset as u32)?;
                put32(&mut header, item + 20, strings.len() as u32)?;
            }
            LC_DYSYMTAB => zero(&mut header, item + 8, item + command.size)?,
            LC_DYLD_INFO | LC_DYLD_INFO_ONLY => {
                require(command.size >= 48, "Truncated dyld info")?;
                zero(&mut header, item + 8, item + 48)?;
                put32(&mut header, item + 40, export_offset as u32)?;
                put32(&mut header, item + 44, exports.len() as u32)?;
            }
            LC_DYLD_EXPORTS_TRIE => {
                require(command.size >= 16, "Truncated export command")?;
                put32(&mut header, item + 8, export_offset as u32)?;
                put32(&mut header, item + 12, exports.len() as u32)?;
            }
            LC_CODE_SIGNATURE
            | LC_SEGMENT_SPLIT_INFO
            | LC_FUNCTION_STARTS
            | LC_DATA_IN_CODE
            | LC_DYLIB_CODE_SIGN_DRS
            | LC_LINKER_OPTIMIZATION_HINT
            | LC_DYLD_CHAINED_FIXUPS => {
                require(command.size >= 16, "Truncated link-edit command")?;
                put_u64(&mut header, item + 8, 0)?;
            }
            _ => {}
        }
    }
    let mut output = vec![0u8; link_offset];
    for segment in image
        .segments
        .iter()
        .filter(|s| s.name != "__LINKEDIT" && s.length > 0)
    {
        let data = segments.get(&segment.name);
        let offset = offsets.get(&segment.name);
        let (Some(data), Some(&offset)) = (data, offset) else {
            bail!("Missing extracted segment data")
        };
        require(
            data.len() == segment.length,
            "Missing extracted segment data",
        )?;
        output[offset..offset + data.len()].copy_from_slice(data);
    }
    require(
        header.len() <= output.len(),
        "Extracted header exceeds __TEXT",
    )?;
    output[..header.len()].copy_from_slice(&header);
    output.extend_from_slice(&linkedit);
    Image::parse(&output, true)?;
    Ok(output)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A Mach-O header with the given segments `(name, vmaddr, vmsize, fileoff, filesize)`
    /// and extra raw load commands.
    pub(crate) fn header(segments: &[(&str, u64, u64, u64, u64)], extra: &[Vec<u8>]) -> Vec<u8> {
        let mut commands = vec![];
        for (name, vmaddr, vmsize, fileoff, filesize) in segments {
            let mut command = vec![0u8; 72];
            command[..4].copy_from_slice(&LC_SEGMENT_64.to_le_bytes());
            command[4..8].copy_from_slice(&72u32.to_le_bytes());
            command[8..8 + name.len()].copy_from_slice(name.as_bytes());
            command[24..32].copy_from_slice(&vmaddr.to_le_bytes());
            command[32..40].copy_from_slice(&vmsize.to_le_bytes());
            command[40..48].copy_from_slice(&fileoff.to_le_bytes());
            command[48..56].copy_from_slice(&filesize.to_le_bytes());
            commands.push(command);
        }
        commands.extend(extra.iter().cloned());
        let table: Vec<u8> = commands.concat();
        let mut out = vec![0u8; 32];
        out[..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        out[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes());
        out[16..20].copy_from_slice(&(commands.len() as u32).to_le_bytes());
        out[20..24].copy_from_slice(&(table.len() as u32).to_le_bytes());
        out[24..28].copy_from_slice(&0x8000_0000u32.to_le_bytes());
        out.extend_from_slice(&table);
        out
    }

    fn symtab(symoff: u32, nsyms: u32, stroff: u32, strsize: u32) -> Vec<u8> {
        let mut command = vec![0u8; 24];
        command[..4].copy_from_slice(&LC_SYMTAB.to_le_bytes());
        command[4..8].copy_from_slice(&24u32.to_le_bytes());
        for (at, value) in [(8, symoff), (12, nsyms), (16, stroff), (20, strsize)] {
            command[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        command
    }

    fn nlist(strx: u32, kind: u8, value: u64) -> Vec<u8> {
        let mut entry = strx.to_le_bytes().to_vec();
        entry.extend_from_slice(&[kind, 0, 0, 0]);
        entry.extend_from_slice(&value.to_le_bytes());
        entry
    }

    #[test]
    fn slide_pointers_unpack_their_target() {
        // Plain pointer: offset 0x1234, high8 0x80, next 0.
        assert_eq!(unpacked_target(0x1234 | 0x80 << 34), 0x8000_0000_0000_1234);
        // Authenticated pointer: diversity bits are not part of the target.
        assert_eq!(unpacked_target(1 << 63 | 0xffff << 34 | 0x10), 0x10);
    }

    #[test]
    fn a_shared_cache_image_becomes_a_standalone_file() {
        let text = 0x1_8000_0000u64;
        let data = text + 0x4000;
        let header = header(
            &[
                ("__TEXT", text, 0x4000, 0x1000, 0x4000),
                ("__DATA", data, 0x4000, 0x5000, 0x10),
                ("__LINKEDIT", data + 0x4000, 0x4000, 0x9000, 0x100),
            ],
            &[symtab(0x9000, 2, 0x9100, 0x40)],
        );
        let mut text_bytes = vec![0x11u8; 0x4000];
        text_bytes[..header.len()].copy_from_slice(&header);
        // __DATA page with a chain of two slid pointers at offsets 0 and 8.
        let mut data_bytes = vec![0u8; 0x4000];
        let first = 0x100u64 | 1 << 52;
        let second = 0x200u64 | 0x80 << 34;
        data_bytes[..8].copy_from_slice(&first.to_le_bytes());
        data_bytes[8..16].copy_from_slice(&second.to_le_bytes());
        let mut slide = vec![0u8; 24];
        slide[..4].copy_from_slice(&5u32.to_le_bytes());
        slide[4..8].copy_from_slice(&0x4000u32.to_le_bytes());
        slide[8..12].copy_from_slice(&1u32.to_le_bytes());
        slide[16..24].copy_from_slice(&text.to_le_bytes());
        slide.extend_from_slice(&0u16.to_le_bytes());
        let symbols = [
            nlist(0x10, 0xf, text + 0x100),
            nlist(0x20, 0xf, text + 0x200),
        ]
        .concat();
        let mut strings = vec![0u8; 0x40];
        strings[0x10..0x16].copy_from_slice(b"_main\0");
        strings[0x20..0x2a].copy_from_slice(b"_x.cold.1\0");
        let output = dyld(
            &header,
            vec![
                Region {
                    address: text,
                    data: text_bytes,
                },
                Region {
                    address: data,
                    data: data_bytes,
                },
            ],
            b"EXPORTS!",
            &[Region {
                address: data,
                data: slide,
            }],
            &symbols,
            &[Region {
                address: 0,
                data: strings,
            }],
        )
        .unwrap();
        let image = Image::parse(&output, true).unwrap();
        assert_eq!(
            u32_at(&output, 24).unwrap(),
            0,
            "MH_DYLIB_IN_CACHE is cleared"
        );
        let data_segment = image.segments.iter().find(|s| s.name == "__DATA").unwrap();
        assert_eq!(data_segment.offset, 0x4000);
        assert_eq!(u64_at(&output, 0x4000).unwrap(), text + 0x100);
        assert_eq!(
            u64_at(&output, 0x4008).unwrap(),
            (text + 0x200) | 0x80 << 56
        );
        let names: Vec<_> = image
            .symbols(None)
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["_main", "x.cold.1"]);
        assert!(output.ends_with(b"EXPORTS!"));
    }

    #[test]
    fn fairplay_is_cut_out_of_the_kernel_collection_with_resolved_imports() {
        // Collection: outer header with two fileset entries; members at 0x4000 and 0x8000.
        let entry = |fileoff: u64, name: &str| {
            let size = (32 + name.len() + 1).next_multiple_of(8);
            let mut command = vec![0u8; size];
            command[..4].copy_from_slice(&LC_FILESET_ENTRY.to_le_bytes());
            command[4..8].copy_from_slice(&(size as u32).to_le_bytes());
            command[16..24].copy_from_slice(&fileoff.to_le_bytes());
            command[24..28].copy_from_slice(&32u32.to_le_bytes());
            command[32..32 + name.len()].copy_from_slice(name.as_bytes());
            command
        };
        let outer = header(
            &[("__TEXT", 0, 0x10000, 0, 0x10000)],
            &[
                entry(0x4000, "com.apple.kernel"),
                entry(0x8000, "com.apple.driver.FairPlayIOKit"),
            ],
        );
        let mut collection = vec![0u8; 0x10000];
        collection[..outer.len()].copy_from_slice(&outer);
        // Kernel: exports _IOLog at 0xfff0 from its symtab at 0xc000.
        let kernel_header = header(
            &[("__TEXT", 0xfff0_0000, 0x1000, 0x4000, 0x1000)],
            &[symtab(0xc000, 1, 0xc100, 0x10)],
        );
        collection[0x4000..0x4000 + kernel_header.len()].copy_from_slice(&kernel_header);
        collection[0xc000..0xc010].copy_from_slice(&nlist(1, 0xf, 0xfff0));
        collection[0xc100..0xc108].copy_from_slice(b"\0_IOLog\0");
        // FairPlay: imports _IOLog, symtab at 0xd000.
        let fairplay = header(
            &[("__TEXT", 0xaaa0_0000, 0x1000, 0x8000, 0x1000)],
            &[symtab(0xd000, 1, 0xd100, 0x10)],
        );
        collection[0x8000..0x8000 + fairplay.len()].copy_from_slice(&fairplay);
        collection[0x8800] = 0x42;
        collection[0xd000..0xd010].copy_from_slice(&nlist(1, 0x1, 0));
        collection[0xd100..0xd108].copy_from_slice(b"\0_IOLog\0");

        let output = kernel(&collection).unwrap();
        let image = Image::parse(&output, true).unwrap();
        assert_eq!(output[0x800], 0x42);
        let symbols = image.symbols(None).unwrap();
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[1].name, "_IOLog");
        assert_eq!((symbols[1].kind, symbols[1].value), (3, 0xfff0));

        let without = header(
            &[("__TEXT", 0, 0x10000, 0, 0x10000)],
            &[entry(0x4000, "com.apple.kernel")],
        );
        collection[..without.len()].copy_from_slice(&without);
        assert!(kernel(&collection).is_err());
    }
}
