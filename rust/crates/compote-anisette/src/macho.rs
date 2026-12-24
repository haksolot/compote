//! The Mach-O view the runtime needs: load commands, symbols, exports, and the
//! relocations that move an image to its guest address.

use std::collections::{BTreeMap, HashMap};

use crate::bytes::{Cursor, c_string, check_range, put_u64, slice, u16_at, u32_at, u64_at};
use crate::error::{Error, Result, add_signed, bail, guest_add, require};

const LC_SYMTAB: u32 = 0x2;
const LC_SEGMENT_64: u32 = 0x19;
const LC_DYLD_INFO: u32 = 0x22;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
const LC_DYLD_CHAINED_FIXUPS: u32 = 0x8000_0034;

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
}

#[derive(Debug, Clone)]
pub(crate) struct Section {
    pub offset: usize,
    pub size: usize,
    pub flags: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Symbol {
    pub name: String,
    pub value: u64,
}

pub(crate) type Resolver<'a> = dyn FnMut(&str) -> Result<u64> + 'a;

#[derive(Clone)]
pub(crate) struct MachO {
    pub data: Vec<u8>,
    pub commands: Vec<Command>,
    pub segments: Vec<Segment>,
    pub sections: Vec<Section>,
    pub base: u64,
}

fn fixed_name(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

impl MachO {
    pub fn parse(input: &[u8]) -> Result<Self> {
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
        let (mut commands, mut segments, mut sections) = (vec![], vec![], vec![]);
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
                let name = fixed_name(slice(&data, offset + 8, 16)?);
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
                    require(
                        vmsize <= 1 << 30 && filesize <= 256 << 20,
                        "Mach-O segment exceeds limit",
                    )?;
                    check_range(&data, fileoff as usize, filesize as usize)?;
                }
                for index in 0..nsects {
                    let item = offset + 72 + index * 80;
                    let size = u64_at(&data, item + 40)?;
                    require(
                        size <= isize::MAX as u64,
                        "Mach-O section exceeds host range",
                    )?;
                    sections.push(Section {
                        offset: u32_at(&data, item + 48)? as usize,
                        size: size as usize,
                        flags: u32_at(&data, item + 64)?,
                    });
                }
                segments.push(Segment {
                    name,
                    address: vmaddr,
                    size: vmsize,
                    offset: fileoff as usize,
                    length: filesize as usize,
                });
            }
            offset += size;
        }
        require(
            offset == 32 + length,
            "Mach-O command count does not match its size",
        )?;
        let base = segments
            .iter()
            .find(|s| s.name == "__TEXT")
            .map(|s| s.address)
            .ok_or_else(|| Error::new("Mach-O has no __TEXT"))?;
        Ok(Self {
            data,
            commands,
            segments,
            sections,
            base,
        })
    }

    fn command(&self, kind: u32, minimum: usize) -> Result<Option<usize>> {
        match self.commands.iter().find(|c| c.kind == kind) {
            None => Ok(None),
            Some(command) => {
                require(command.size >= minimum, "Truncated Mach-O command")?;
                Ok(Some(command.offset))
            }
        }
    }

    pub fn contains(&self, address: u64) -> bool {
        self.segments
            .iter()
            .any(|s| address >= s.address && address - s.address < s.size)
    }

    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        let Some(command) = self.command(LC_SYMTAB, 24)? else {
            return Ok(vec![]);
        };
        let symoff = u32_at(&self.data, command + 8)? as usize;
        let nsyms = u32_at(&self.data, command + 12)? as usize;
        let stroff = u32_at(&self.data, command + 16)? as usize;
        let strsize = u32_at(&self.data, command + 20)? as usize;
        require(nsyms <= 1 << 20, "Mach-O symbol count exceeds limit")?;
        check_range(&self.data, stroff, strsize)?;
        let table = slice(&self.data, symoff, nsyms * 16)?;
        (0..nsyms)
            .map(|index| {
                let entry = &table[index * 16..index * 16 + 16];
                let strx = u32_at(entry, 0)? as usize;
                require(strx < strsize, "Mach-O symbol string exceeds table")?;
                Ok(Symbol {
                    name: c_string(&self.data, stroff + strx, stroff + strsize)?,
                    value: u64_at(entry, 8)?,
                })
            })
            .collect()
    }

    /// Symbol-table values first, then the export trie for names it lacks.
    pub fn exports(&self) -> Result<HashMap<String, u64>> {
        let mut result = HashMap::new();
        for symbol in self.symbols()? {
            if symbol.value != 0 {
                result.insert(symbol.name, symbol.value);
            }
        }
        let location = if let Some(command) = self.command(LC_DYLD_EXPORTS_TRIE, 16)? {
            (
                u32_at(&self.data, command + 8)?,
                u32_at(&self.data, command + 12)?,
            )
        } else if let Some(command) = self
            .command(LC_DYLD_INFO_ONLY, 48)?
            .map_or_else(|| self.command(LC_DYLD_INFO, 48), |c| Ok(Some(c)))?
        {
            (
                u32_at(&self.data, command + 40)?,
                u32_at(&self.data, command + 44)?,
            )
        } else {
            return Ok(result);
        };
        if location.1 == 0 {
            return Ok(result);
        }
        let trie = slice(&self.data, location.0 as usize, location.1 as usize)?;
        let mut pending: Vec<(usize, Vec<u8>, Vec<usize>)> = vec![(0, vec![], vec![])];
        let mut visited = 0;
        while let Some((offset, prefix, ancestors)) = pending.pop() {
            require(
                !ancestors.contains(&offset) && prefix.len() <= 4096 && visited < 1 << 20,
                "Invalid Mach-O export trie",
            )?;
            visited += 1;
            let mut cursor = Cursor::new(trie, offset);
            let terminal = cursor.uleb()?;
            require(
                terminal <= (trie.len() - cursor.pos) as u64,
                "Truncated export terminal",
            )?;
            let end = cursor.pos + terminal as usize;
            if terminal > 0 {
                let flags = cursor.uleb()?;
                require(flags <= i32::MAX as u64, "Invalid export flags")?;
                // A re-export names another image's symbol: nothing to load here.
                if flags & 0x08 == 0 {
                    let target = cursor.uleb()?;
                    let name = String::from_utf8_lossy(&prefix).into_owned();
                    let value = if flags & 3 == 2 {
                        target
                    } else {
                        guest_add(self.base, target)?
                    };
                    result.entry(name).or_insert(value);
                }
            }
            cursor.pos = end;
            let children = cursor.byte()?;
            for _ in 0..children {
                let start = cursor.pos;
                cursor.c_string()?;
                let label = &trie[start..cursor.pos - 1];
                let child = cursor.uleb()?;
                require(child < trie.len() as u64, "Export child exceeds trie")?;
                let mut name = prefix.clone();
                name.extend_from_slice(label);
                let mut chain = ancestors.clone();
                chain.push(offset);
                pending.push((child as usize, name, chain));
            }
        }
        Ok(result)
    }

    pub fn relocate(&mut self, address: u64, resolve: &mut Resolver) -> Result<()> {
        if let Some(chained) = self.command(LC_DYLD_CHAINED_FIXUPS, 16)? {
            let offset = u32_at(&self.data, chained + 8)? as usize;
            let size = u32_at(&self.data, chained + 12)? as usize;
            if size != 0 {
                let fixups = slice(&self.data, offset, size)?.to_vec();
                self.relocate_chains(&fixups, address, resolve)?;
            }
        } else if let Some(info) = self
            .command(LC_DYLD_INFO_ONLY, 48)?
            .map_or_else(|| self.command(LC_DYLD_INFO, 48), |c| Ok(Some(c)))?
        {
            for (field, binding) in [(8, false), (16, true), (24, true), (32, true)] {
                let offset = u32_at(&self.data, info + field)? as usize;
                let size = u32_at(&self.data, info + field + 4)? as usize;
                if size > 0 {
                    let stream = slice(&self.data, offset, size)?.to_vec();
                    self.relocate_opcodes(&stream, binding, field == 32, address, resolve)?;
                }
            }
        }
        Ok(())
    }

    /// Replaces pointers to shared-cache functions with their guest stubs.
    pub fn prelink(&mut self, external: &BTreeMap<u64, u64>) -> Result<()> {
        let segments = self.segments.clone();
        for segment in segments {
            if segment.name == "__TEXT" || segment.name == "__LINKEDIT" || segment.length < 8 {
                continue;
            }
            let start = segment.offset + ((8 - segment.address % 8) % 8) as usize;
            let last = segment.offset + segment.length - 8;
            let mut offset = start;
            while offset <= last {
                let pointer = u64_at(&self.data, offset)?;
                if let Some(&replacement) = external.get(&pointer) {
                    put_u64(&mut self.data, offset, replacement)?;
                }
                offset += 8;
            }
        }
        Ok(())
    }

    pub fn relocate_kernel(
        &mut self,
        address: u64,
        kernel_base: u64,
        resolve: &mut Resolver,
    ) -> Result<()> {
        let mut external = HashMap::new();
        for symbol in self.symbols()? {
            if symbol.value != 0 && !self.contains(symbol.value) {
                external.insert(symbol.value, symbol.name);
            }
        }
        let segments = self.segments.clone();
        for segment in segments {
            if ["__TEXT", "__TEXT_EXEC", "__LINKEDIT"].contains(&segment.name.as_str())
                || segment.length < 8
            {
                continue;
            }
            let start = segment.offset + ((4 - segment.address % 4) % 4) as usize;
            let last = segment.offset + segment.length - 8;
            let mut offset = start;
            while offset <= last {
                let raw = u64_at(&self.data, offset)?;
                let target = raw & 0x3fff_ffff;
                if (raw >> 30) & 3 == 0 && target != 0 {
                    let original = guest_add(kernel_base, target)?;
                    if self.contains(original) {
                        put_u64(
                            &mut self.data,
                            offset,
                            guest_add(address, original - self.base)?,
                        )?;
                    } else if let Some(name) = external.get(&original) {
                        let value = resolve(name)?;
                        put_u64(&mut self.data, offset, value)?;
                    }
                }
                offset += 4;
            }
        }
        Ok(())
    }

    fn segment_offset(&self, index: usize, offset: u64) -> Result<usize> {
        let segment = self
            .segments
            .get(index)
            .ok_or_else(|| Error::new("Fixup segment index exceeds image"))?;
        require(
            offset <= segment.length as u64 && 8 <= segment.length as u64 - offset,
            "Fixup exceeds segment",
        )?;
        Ok(segment.offset + offset as usize)
    }

    fn relocate_opcodes(
        &mut self,
        stream: &[u8],
        binding: bool,
        lazy: bool,
        address: u64,
        resolve: &mut Resolver,
    ) -> Result<()> {
        let mut cursor = Cursor::new(stream, 0);
        let mut segment = 0usize;
        let mut offset = 0u64;
        let mut kind = 1u8;
        let mut symbol = String::new();
        let mut addend = 0i64;
        let limit = (self.data.len() / 8) as u64;

        macro_rules! advance {
            ($amount:expr) => {
                offset = guest_add(offset, $amount)?
            };
        }
        macro_rules! apply {
            () => {{
                require(kind == 1, "Unsupported dyld relocation type")?;
                let location = self.segment_offset(segment, offset)?;
                let value = if binding {
                    add_signed(resolve(&symbol)?, addend)?
                } else {
                    let original = u64_at(&self.data, location)?;
                    require(original >= self.base, "Rebase precedes Mach-O base")?;
                    guest_add(address, original - self.base)?
                };
                put_u64(&mut self.data, location, value)?;
                advance!(8);
            }};
        }

        while cursor.pos < stream.len() {
            let byte = cursor.byte()?;
            let (opcode, immediate) = (byte & 0xf0, byte & 15);
            if !binding {
                match opcode {
                    0x00 => return Ok(()),
                    0x10 => kind = immediate,
                    0x20 => {
                        segment = immediate as usize;
                        offset = cursor.uleb()?;
                    }
                    0x30 => advance!(cursor.uleb()?),
                    0x40 => advance!(u64::from(immediate) * 8),
                    0x50 | 0x60 => {
                        let count = if opcode == 0x50 {
                            u64::from(immediate)
                        } else {
                            cursor.uleb()?
                        };
                        require(count <= limit, "Rebase count exceeds image")?;
                        for _ in 0..count {
                            apply!();
                        }
                    }
                    0x70 => {
                        apply!();
                        advance!(cursor.uleb()?);
                    }
                    0x80 => {
                        let count = cursor.uleb()?;
                        let skip = cursor.uleb()?;
                        require(count <= limit, "Rebase count exceeds image")?;
                        for _ in 0..count {
                            apply!();
                            advance!(skip);
                        }
                    }
                    _ => bail!("Unsupported dyld rebase opcode"),
                }
                continue;
            }
            match opcode {
                0x00 => {
                    if !lazy {
                        return Ok(());
                    }
                    segment = 0;
                    offset = 0;
                    kind = 1;
                    symbol.clear();
                    addend = 0;
                }
                0x10 | 0x30 => {}
                0x20 => {
                    cursor.uleb()?;
                }
                0x40 => symbol = cursor.c_string()?,
                0x50 => kind = immediate,
                0x60 => addend = cursor.sleb()?,
                0x70 => {
                    segment = immediate as usize;
                    offset = cursor.uleb()?;
                }
                0x80 => advance!(cursor.uleb()?),
                0x90 => apply!(),
                0xa0 => {
                    apply!();
                    advance!(cursor.uleb()?);
                }
                0xb0 => {
                    apply!();
                    advance!(u64::from(immediate) * 8);
                }
                0xc0 => {
                    let count = cursor.uleb()?;
                    let skip = cursor.uleb()?;
                    require(count <= limit, "Bind count exceeds image")?;
                    for _ in 0..count {
                        apply!();
                        advance!(skip);
                    }
                }
                _ => bail!("Unsupported dyld bind opcode"),
            }
        }
        Ok(())
    }

    fn relocate_chains(
        &mut self,
        fixups: &[u8],
        address: u64,
        resolve: &mut Resolver,
    ) -> Result<()> {
        require(u32_at(fixups, 0)? == 0, "Unsupported chained fixup version")?;
        let starts = u32_at(fixups, 4)? as usize;
        let imports = chained_imports(fixups)?;
        let count = u32_at(fixups, starts)? as usize;
        require(
            count <= self.segments.len(),
            "Chained fixup segments exceed image",
        )?;
        check_range(fixups, starts + 4, count * 4)?;
        for index in 0..count {
            let relative = u32_at(fixups, starts + 4 + index * 4)? as usize;
            if relative == 0 {
                continue;
            }
            let table = starts + relative;
            let size = u32_at(fixups, table)? as usize;
            check_range(fixups, table, size)?;
            let page_size = u16_at(fixups, table + 4)? as usize;
            let format = u16_at(fixups, table + 6)?;
            let pages = u16_at(fixups, table + 20)? as usize;
            require(
                size >= 22 && page_size >= 4096 && pages <= (size - 22) / 2,
                "Invalid chained page table",
            )?;
            for page in 0..pages {
                let start = u16_at(fixups, table + 22 + page * 2)?;
                if start == 0xffff {
                    continue;
                }
                require(start & 0x8000 == 0, "Unsupported multi-start chained page")?;
                let mut offset = start as usize;
                loop {
                    require(offset <= page_size - 8, "Chained fixup leaves page")?;
                    let location =
                        self.segment_offset(index, (page * page_size + offset) as u64)?;
                    let raw = u64_at(&self.data, location)?;
                    let (value, next) =
                        self.decode_chain(raw, format, address, &imports, resolve)?;
                    put_u64(&mut self.data, location, value)?;
                    if next == 0 {
                        break;
                    }
                    offset += next;
                }
            }
        }
        Ok(())
    }

    fn decode_chain(
        &self,
        raw: u64,
        format: u16,
        address: u64,
        imports: &[(String, i64)],
        resolve: &mut Resolver,
    ) -> Result<(u64, usize)> {
        let arm = [1u16, 7, 9, 10, 12].contains(&format);
        if !(arm || format == 2 || format == 6) {
            bail!("Unsupported chained pointer format {format}");
        }
        let bind;
        let auth;
        let next;
        if arm {
            bind = (raw >> 62) & 1 == 1;
            auth = (raw >> 63) & 1 == 1;
            let stride = if format == 7 || format == 9 { 4 } else { 8 };
            next = ((raw >> 51) & 0x7ff) as usize * stride;
        } else {
            bind = (raw >> 63) & 1 == 1;
            auth = false;
            next = ((raw >> 51) & 0xfff) as usize * 4;
        }
        if bind {
            let (ordinal, addend) = if arm {
                let ordinal = if format == 12 {
                    raw & 0xff_ffff
                } else {
                    raw & 0xffff
                };
                let addend = if auth {
                    0
                } else {
                    let field = (raw >> 32) & 0x7ffff;
                    ((field << 45) as i64) >> 45
                };
                (ordinal as usize, addend)
            } else {
                ((raw & 0xff_ffff) as usize, ((raw >> 24) & 0xff) as i64)
            };
            let (symbol, imported) = imports
                .get(ordinal)
                .ok_or_else(|| Error::new("Chained import ordinal exceeds table"))?;
            let total = imported
                .checked_add(addend)
                .ok_or_else(|| Error::new("Chained addend overflow"))?;
            return Ok((add_signed(resolve(symbol)?, total)?, next));
        }
        let mut target = if arm {
            if auth {
                raw & 0xffff_ffff
            } else {
                raw & 0x7ff_ffff_ffff
            }
        } else {
            let high8 = (raw >> 36) & 0xff;
            (high8 << 56) | (raw & 0xf_ffff_ffff)
        };
        if format == 2 || (format == 1 && !auth) {
            require(target >= self.base, "Chained rebase precedes image base")?;
            target -= self.base;
        }
        Ok((guest_add(address, target)?, next))
    }
}

fn chained_imports(fixups: &[u8]) -> Result<Vec<(String, i64)>> {
    let offset = u32_at(fixups, 8)? as usize;
    let strings = u32_at(fixups, 12)? as usize;
    let count = u32_at(fixups, 16)? as usize;
    let format = u32_at(fixups, 20)?;
    let symbols_format = u32_at(fixups, 24)?;
    require(
        count <= 1 << 20 && [1, 2, 3].contains(&format) && symbols_format == 0,
        "Unsupported chained imports",
    )?;
    let stride = match format {
        1 => 4,
        2 => 8,
        _ => 16,
    };
    check_range(fixups, offset, count * stride)?;
    (0..count)
        .map(|index| {
            let item = offset + index * stride;
            let (name_offset, addend) = match format {
                3 => (
                    (u64_at(fixups, item)? >> 32) as usize,
                    u64_at(fixups, item + 8)? as i64,
                ),
                2 => (
                    (u32_at(fixups, item)? >> 9) as usize,
                    i64::from(u32_at(fixups, item + 4)? as i32),
                ),
                _ => ((u32_at(fixups, item)? >> 9) as usize, 0),
            };
            require(
                name_offset < fixups.len() && strings <= fixups.len() - name_offset,
                "Invalid chained import name",
            )?;
            Ok((
                c_string(fixups, strings + name_offset, fixups.len())?,
                addend,
            ))
        })
        .collect()
}
