use super::{Allocation, HEAP_BASE, HEAP_SIZE, Services};
use crate::error::{Error, Result, guest_add, guest_align, require};

impl Services {
    pub fn allocate(&mut self, size: u64, alignment: u64) -> Result<u64> {
        require(
            size <= HEAP_SIZE
                && alignment > 0
                && alignment <= HEAP_SIZE
                && alignment.is_power_of_two(),
            "Invalid guest allocation",
        )?;
        let reserved = guest_align(size.max(1), alignment)?;
        if let Some(address) = self.take_free_block(reserved, alignment)? {
            self.allocations
                .insert(address, Allocation { size, reserved });
            return Ok(address);
        }
        let previous = self.heap_cursor;
        let cursor = guest_align(previous, alignment)?;
        require(cursor <= HEAP_SIZE - reserved, "Guest heap exhausted")?;
        let address = HEAP_BASE + cursor;
        self.heap_cursor = cursor + reserved;
        if cursor > previous {
            self.free_blocks.push(HEAP_BASE + previous..address);
        }
        self.allocations
            .insert(address, Allocation { size, reserved });
        Ok(address)
    }

    fn take_free_block(&mut self, reserved: u64, alignment: u64) -> Result<Option<u64>> {
        for index in 0..self.free_blocks.len() {
            let block = self.free_blocks[index].clone();
            let start = guest_align(block.start, alignment)?;
            if start > block.end || block.end - start < reserved {
                continue;
            }
            let end = start + reserved;
            let mut replacements = vec![];
            if block.start < start {
                replacements.push(block.start..start);
            }
            if end < block.end {
                replacements.push(end..block.end);
            }
            self.free_blocks.splice(index..=index, replacements);
            return Ok(Some(start));
        }
        Ok(None)
    }

    pub fn release(&mut self, address: u64) -> Result<()> {
        let allocation = self
            .allocations
            .remove(&address)
            .ok_or_else(|| Error::new("Free of unknown guest pointer"))?;
        self.engine
            .write(address, &vec![0; allocation.reserved as usize])?;
        // free_blocks stays sorted and coalesced: only neighbours of the insertion point merge.
        let mut block = address..address + allocation.reserved;
        let mut index = self.free_blocks.partition_point(|b| b.start < block.start);
        if index < self.free_blocks.len() && self.free_blocks[index].start == block.end {
            block = block.start..self.free_blocks.remove(index).end;
        }
        if index > 0 && self.free_blocks[index - 1].end == block.start {
            index -= 1;
            block = self.free_blocks.remove(index).start..block.end;
        }
        if block.end == HEAP_BASE + self.heap_cursor {
            self.heap_cursor -= block.end - block.start;
        } else {
            self.free_blocks.insert(index, block);
        }
        Ok(())
    }

    pub(super) fn memory_service(&mut self, name: &str) -> Result<bool> {
        match name {
            "malloc" | "mallocTypedVariable" | "mallocLock" | "mallocTyped" | "mallocAligned" => {
                let size = match name {
                    "mallocLock" => 8,
                    "mallocTypedVariable" => self.argument(1)?,
                    "mallocTyped" => u64::from(
                        self.engine.read_u32(guest_add(self.argument(0)?, 44)?)? & 0xff_ffff,
                    ),
                    _ => self.argument(0)?,
                };
                let alignment = if name == "mallocAligned" {
                    self.argument(1)?
                } else {
                    16
                };
                let address = self.allocate(size, alignment)?;
                if name == "mallocLock" {
                    self.engine.write_u64(address, 0)?;
                }
                self.result(address)?;
            }
            "mallocGoodSize" => self.result(guest_align(self.argument(0)?.max(1), 16)?)?,
            "mallocSize" => {
                let size = self
                    .allocations
                    .get(&self.argument(0)?)
                    .map_or(0, |a| a.reserved);
                self.result(size)?;
            }
            "free" | "freeTyped" => {
                let address = self.argument(if name == "free" { 0 } else { 1 })?;
                if address != 0 {
                    self.release(address)?;
                }
                self.result(0)?;
            }
            "calloc" => {
                let count = self.argument(0)?;
                let size = self.argument(1)?;
                let total = count
                    .checked_mul(size)
                    .ok_or_else(|| Error::new("Allocation size overflow"))?;
                let address = self.allocate(total, 16)?;
                self.engine.write(address, &vec![0; total as usize])?;
                self.result(address)?;
            }
            "realloc" => {
                let old = self.argument(0)?;
                let size = self.argument(1)?;
                if old == 0 {
                    let address = self.allocate(size, 16)?;
                    self.result(address)?;
                    return Ok(true);
                }
                let mut allocation = *self
                    .allocations
                    .get(&old)
                    .ok_or_else(|| Error::new("Reallocation of unknown guest pointer"))?;
                if size <= allocation.reserved {
                    allocation.size = size;
                    self.allocations.insert(old, allocation);
                    self.result(old)?;
                } else {
                    let address = self.allocate(size, 16)?;
                    let bytes = self.engine.read(old, allocation.size)?;
                    self.engine.write(address, &bytes)?;
                    self.release(old)?;
                    self.result(address)?;
                }
            }
            "mmap" | "vmAllocate" => {
                let size = self.argument(if name == "mmap" { 1 } else { 2 })?;
                let address = self.allocate(size, 4096)?;
                self.engine.write(address, &vec![0; size as usize])?;
                if name == "vmAllocate" {
                    self.engine.write_u64(self.argument(1)?, address)?;
                }
                self.result(if name == "mmap" { address } else { 0 })?;
            }
            "munmap" | "vmDeallocate" => {
                let address = self.argument(if name == "munmap" { 0 } else { 1 })?;
                match self.release(address) {
                    Ok(()) => self.result(0)?,
                    Err(_) => self.result(if name == "munmap" { u64::MAX } else { 1 })?,
                }
            }
            "memmove" | "checkedMemcpy" => {
                let destination = self.argument(0)?;
                let source = self.argument(1)?;
                let size = self.argument(2)?;
                if name == "checkedMemcpy" {
                    require(size <= self.argument(3)?, "Checked copy exceeds buffer")?;
                }
                let bytes = self.engine.read(source, size)?;
                self.engine.write(destination, &bytes)?;
                self.result(destination)?;
            }
            "memset" | "checkedMemset" | "bzero" => {
                let destination = self.argument(0)?;
                let size = self.argument(if name == "bzero" { 1 } else { 2 })?;
                let byte = if name == "bzero" {
                    0
                } else {
                    self.argument(1)? as u8
                };
                if name == "checkedMemset" {
                    require(size <= self.argument(3)?, "Checked fill exceeds buffer")?;
                }
                require(size <= 64 << 20, "Guest fill exceeds limit")?;
                self.engine.write(destination, &vec![byte; size as usize])?;
                self.result(destination)?;
            }
            "memcmp" | "strcmp" | "strncmp" => {
                let left = self.argument(0)?;
                let right = self.argument(1)?;
                let count = if name == "strcmp" {
                    4096
                } else {
                    self.argument(2)?
                };
                require(count <= 64 << 20, "Guest comparison exceeds limit")?;
                let mut comparison: i64 = 0;
                if name == "memcmp" {
                    let a = self.engine.read(left, count)?;
                    let b = self.engine.read(right, count)?;
                    comparison = match a.cmp(&b) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    };
                } else {
                    // Page-bounded chunks: neither string is read past its terminator's page.
                    let mut offset = 0u64;
                    'compare: while offset < count {
                        let l = guest_add(left, offset)?;
                        let r = guest_add(right, offset)?;
                        let length = (count - offset).min(4096 - l % 4096).min(4096 - r % 4096);
                        let a = self.engine.read(l, length)?;
                        let b = self.engine.read(r, length)?;
                        for (x, y) in a.iter().zip(&b) {
                            if x != y {
                                comparison = i64::from(*x) - i64::from(*y);
                                break 'compare;
                            }
                            if *x == 0 {
                                break 'compare;
                            }
                        }
                        offset += length;
                    }
                }
                self.result(comparison as u64)?;
            }
            "strlen" => {
                let length = self.bytes_until_zero(self.argument(0)?, 4096)?.len();
                self.result(length as u64)?;
            }
            "strnlen" => {
                let address = self.argument(0)?;
                let limit = self.argument(1)?;
                require(limit <= 64 << 20, "Guest string exceeds limit")?;
                let mut length = 0u64;
                while length < limit {
                    let current = guest_add(address, length)?;
                    let count = (limit - length).min(4096 - current % 4096);
                    let chunk = self.engine.read(current, count)?;
                    if let Some(zero) = chunk.iter().position(|&b| b == 0) {
                        length += zero as u64;
                        break;
                    }
                    length += count;
                }
                self.result(length)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
