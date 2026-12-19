//! One isolated guest machine: an engine, its images and its virtual services.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::engine::{Engine, LR, Reg, X0};
use crate::error::{Error, Result, add_signed, guest_add, guest_align, require};
use crate::profile::{Configuration, Profile};
use crate::services::{Callout, HEAP_BASE, HEAP_SIZE, Services};

pub(crate) const RETURN_ADDRESS: u64 = 0x1_0000_0000;
const SCRATCH_BASE: u64 = 0x3000_0000_0000;
const SCRATCH_SIZE: u64 = 32 << 20;
const STACK_BASE: u64 = 0x5000_0000_0000;
const STACK_SIZE: u64 = 8 << 20;
const STACK_END: u64 = STACK_BASE + STACK_SIZE;

/// Runs the kernel FairPlay call on an indirect buffer: the updated buffer and status.
pub(crate) type FairPlayHandler = Box<dyn Fn(&[u8]) -> Result<(Vec<u8>, i32)>>;
/// Delivers a kernel Mach RPC to the FairPlay daemon: its reply.
pub(crate) type MachRpcHandler = Box<dyn Fn(&[u8], usize) -> Result<Vec<u8>>>;

/// Services that run another machine, set once all machines exist.
#[derive(Default)]
pub(crate) struct Callouts {
    pub fair_play: Option<FairPlayHandler>,
    pub mach_rpc: Option<MachRpcHandler>,
}

pub(crate) struct Machine {
    pub engine: Engine,
    pub services: Rc<RefCell<Services>>,
    pub callouts: Rc<RefCell<Callouts>>,
    scratch_cursor: Cell<u64>,
}

fn required_images(name: &str) -> &'static [&'static str] {
    match name {
        "commerce" => &["commerce", "CoreFP", "AppleMediaServices"],
        "adid" => &["adid"],
        "fairplayd" => &["fairplayd"],
        _ => &["FairPlayIOKit"],
    }
}

impl Machine {
    pub fn new(name: &str, profile: &Arc<Profile>, pause_run_loop: bool) -> Result<Rc<Machine>> {
        let engine = Engine::new()?;
        for (address, size) in [
            (RETURN_ADDRESS, 4096),
            (SCRATCH_BASE, SCRATCH_SIZE),
            (HEAP_BASE, HEAP_SIZE),
            (STACK_BASE, STACK_SIZE),
        ] {
            engine.map(address, size)?;
        }
        engine.write_return_trap(RETURN_ADDRESS)?;
        let services = Rc::new(RefCell::new(Services::new(
            engine.clone(),
            profile.clone(),
            pause_run_loop,
        )?));
        let callouts = Rc::new(RefCell::new(Callouts::default()));
        let required = required_images(name);
        if required.contains(&"AppleMediaServices") {
            map_shared_cache_tables(&engine, profile)?;
        }
        for image in profile.images.iter().filter(|i| required.contains(&i.name)) {
            for (start, end) in image.pages()? {
                engine.map(start, end - start)?;
            }
            for segment in image.segments.iter().filter(|s| s.length > 0) {
                require(
                    segment.offset <= image.data.len()
                        && segment.length <= image.data.len() - segment.offset
                        && segment.length as u64 <= segment.size,
                    "Image segment exceeds file",
                )?;
                engine.write(
                    segment.address,
                    &image.data[segment.offset..segment.offset + segment.length],
                )?;
            }
        }
        let machine = Rc::new(Machine {
            engine: engine.clone(),
            services,
            callouts,
            scratch_cursor: Cell::new(0),
        });
        let weak = Rc::downgrade(&machine);
        engine.hook_services(
            crate::services::SERVICES_BASE,
            crate::services::SERVICES_BASE + 0x80000,
            move |address| {
                if let Some(machine) = weak.upgrade() {
                    machine.service(address);
                }
            },
        )?;
        Ok(machine)
    }

    /// Runs the service at `address`, from the code hook. A failure stops the engine.
    fn service(&self, address: u64) {
        let outcome = self.run_service(address);
        if let Err(error) = outcome {
            if let Ok(mut services) = self.services.try_borrow_mut() {
                services.fault.get_or_insert(error);
            }
            self.engine.stop();
        }
    }

    fn run_service(&self, address: u64) -> Result<()> {
        let callout = self
            .services
            .try_borrow_mut()
            .map_err(|_| Error::new("Guest service re-entered"))?
            .dispatch_address(address)?;
        match callout {
            None => Ok(()),
            Some(Callout::IoConnect(call)) => {
                let (updated, status) = {
                    let callouts = self.callouts.borrow();
                    let handler = callouts
                        .fair_play
                        .as_ref()
                        .ok_or_else(|| Error::new("Missing virtual FairPlay service"))?;
                    handler(&call.indirect)?
                };
                self.services
                    .borrow_mut()
                    .io_connect_finish(call, updated, status)
            }
            Some(Callout::MachRpc {
                address,
                request,
                capacity,
            }) => {
                let reply = {
                    let callouts = self.callouts.borrow();
                    let handler = callouts
                        .mach_rpc
                        .as_ref()
                        .ok_or_else(|| Error::new("Missing Mach RPC handler"))?;
                    handler(&request, capacity)?
                };
                self.services
                    .borrow_mut()
                    .finish_mach_rpc(address, capacity, &reply)
            }
        }
    }

    pub fn clear_scratch(&self) {
        let cursor = self.scratch_cursor.replace(0);
        if cursor != 0 {
            let _ = self.engine.write(SCRATCH_BASE, &vec![0; cursor as usize]);
        }
    }

    /// Reserves scratch memory holding `data`, zero-padded to `size`.
    pub fn scratch(&self, data: &[u8], size: Option<u64>) -> Result<u64> {
        let size = size.unwrap_or(data.len() as u64);
        require(
            size <= SCRATCH_SIZE && data.len() as u64 <= size,
            "Invalid scratch allocation",
        )?;
        let reserved = guest_align(size.max(1), 16)?;
        let cursor = self.scratch_cursor.get();
        require(
            cursor <= SCRATCH_SIZE - reserved,
            "Guest scratch area exhausted",
        )?;
        let address = SCRATCH_BASE + cursor;
        self.scratch_cursor.set(cursor + reserved);
        if data.is_empty() {
            self.engine.write(address, &vec![0; size as usize])?;
        } else {
            self.engine.write(address, data)?;
        }
        Ok(address)
    }

    pub fn invoke(&self, address: u64, arguments: &[u64]) -> Result<u64> {
        require(address != 0, "Missing guest entry point")?;
        for index in 0..8 {
            self.engine.set_reg(
                Reg::X(index as u8),
                arguments.get(index).copied().unwrap_or(0),
            )?;
        }
        let extra = arguments.len().saturating_sub(8);
        let stack = (STACK_END - extra as u64 * 8) & !15;
        for index in 0..extra {
            self.engine
                .write_u64(stack + index as u64 * 8, arguments[index + 8])?;
        }
        self.engine.set_reg(Reg::Sp, stack)?;
        self.engine.set_reg(LR, RETURN_ADDRESS)?;
        {
            let mut services = self.services.borrow_mut();
            services.fault = None;
            services.paused_at_run_loop = false;
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut next = address;
        loop {
            require(Instant::now() < deadline, "Guest execution timed out")?;
            match self.engine.start(next, RETURN_ADDRESS, 60_000_000) {
                Ok(()) => break,
                Err(error) => {
                    if let Some(fault) = self.services.borrow_mut().fault.take() {
                        return Err(fault);
                    }
                    if !self.emulate_unsupported_instruction().unwrap_or(false) {
                        let pc = self.engine.reg(Reg::Pc)?;
                        let lr = self.engine.reg(LR)?;
                        return Err(Error::new(format!(
                            "Guest failed at 0x{pc:x} (LR 0x{lr:x}): {error:?}. Retrying will not help; \
                             the Apple build is {}",
                            Configuration::get().build.cache_name
                        )));
                    }
                    next = self.engine.reg(Reg::Pc)?;
                }
            }
        }
        let paused = {
            let mut services = self.services.borrow_mut();
            if let Some(fault) = services.fault.take() {
                return Err(fault);
            }
            services.paused_at_run_loop
        };
        let pc = self.engine.reg(Reg::Pc)?;
        require(
            pc == RETURN_ADDRESS || paused,
            "Guest stopped before returning",
        )?;
        self.engine.reg(X0)
    }

    fn general(&self, index: u32, mask: u64) -> Result<u64> {
        if index == 31 {
            Ok(0)
        } else {
            Ok(self.engine.reg(Reg::X(index as u8))? & mask)
        }
    }

    fn base_register(index: u32) -> Reg {
        if index == 31 {
            Reg::Sp
        } else {
            Reg::X(index as u8)
        }
    }

    fn read_width(&self, address: u64, width: u64) -> Result<u64> {
        Ok(match width {
            1 => u64::from(self.engine.read_u8(address)?),
            2 => u64::from(self.engine.read_u16(address)?),
            4 => u64::from(self.engine.read_u32(address)?),
            _ => self.engine.read_u64(address)?,
        })
    }

    fn write_width(&self, value: u64, address: u64, width: u64) -> Result<()> {
        match width {
            1 => self.engine.write_u8(address, value as u8),
            2 => self.engine.write_u16(address, value as u16),
            4 => self.engine.write_u32(address, value as u32),
            _ => self.engine.write_u64(address, value),
        }
    }

    /// Executes, in software, an instruction Unicorn rejects, and steps past it.
    fn emulate_unsupported_instruction(&self) -> Result<bool> {
        let pc = self.engine.reg(Reg::Pc)?;
        let Ok(instruction) = self.engine.read_u32(pc) else {
            return Ok(false);
        };
        let handled = self.emulate_sha3(instruction)?
            || self.emulate_authenticated_load(instruction)?
            || self.emulate_load_acquire_rcpc(instruction)?
            || self.emulate_atomic(instruction)?;
        if handled {
            self.engine.set_reg(Reg::Pc, guest_add(pc, 4)?)?;
        }
        Ok(handled)
    }

    /// ARMv8.2 SHA3 EOR3 / BCAX.
    fn emulate_sha3(&self, instruction: u32) -> Result<bool> {
        let eor3 = instruction & 0xffe0_8000 == 0xce00_0000;
        let bcax = instruction & 0xffe0_8000 == 0xce20_0000;
        if !eor3 && !bcax {
            return Ok(false);
        }
        let first = self.engine.vector((instruction >> 5) & 31)?;
        let second = self.engine.vector((instruction >> 16) & 31)?;
        let third = self.engine.vector((instruction >> 10) & 31)?;
        let mut result = [0u8; 16];
        for i in 0..16 {
            result[i] = if eor3 {
                first[i] ^ second[i] ^ third[i]
            } else {
                first[i] ^ (second[i] & !third[i])
            };
        }
        self.engine.set_vector(instruction & 31, result)?;
        Ok(true)
    }

    /// ARMv8.3 PAuth LDRAA / LDRAB, without authentication.
    fn emulate_authenticated_load(&self, instruction: u32) -> Result<bool> {
        if instruction & 0xff20_0400 != 0xf820_0400 {
            return Ok(false);
        }
        let s = (instruction >> 22) & 1;
        let imm9 = (instruction >> 12) & 0x1ff;
        let signed10 = ((i64::from((s << 9) | imm9)) << 54) >> 54;
        let base_index = (instruction >> 5) & 31;
        let destination = instruction & 31;
        let base = self.engine.reg(Self::base_register(base_index))?;
        let address = add_signed(base, signed10 * 8)?;
        let value = self.engine.read_u64(address)?;
        if instruction & (1 << 11) != 0 {
            self.engine
                .set_reg(Self::base_register(base_index), address)?;
        }
        if destination != 31 {
            self.engine.set_reg(Reg::X(destination as u8), value)?;
        }
        Ok(true)
    }

    /// ARMv8.3 LRCPC LDAPRB / LDAPRH / LDAPR.
    fn emulate_load_acquire_rcpc(&self, instruction: u32) -> Result<bool> {
        if instruction & 0x3fff_fc00 != 0x38bf_c000 {
            return Ok(false);
        }
        let width = 1u64 << ((instruction >> 30) & 3);
        let address = self
            .engine
            .reg(Self::base_register((instruction >> 5) & 31))?;
        let value = self.read_width(address, width)?;
        let destination = instruction & 31;
        if destination != 31 {
            self.engine.set_reg(Reg::X(destination as u8), value)?;
        }
        Ok(true)
    }

    /// ARMv8.1 LSE CAS, SWP and LD<op>.
    fn emulate_atomic(&self, instruction: u32) -> Result<bool> {
        let cas = instruction & 0x3fa0_7c00 == 0x08a0_7c00;
        let swp = instruction & 0x3f20_fc00 == 0x3820_8000;
        let ldop = instruction & 0x3f20_8c00 == 0x3820_0000;
        if !cas && !swp && !ldop {
            return Ok(false);
        }
        let width = 1u64 << ((instruction >> 30) & 3);
        let mask = if width == 8 {
            u64::MAX
        } else {
            (1u64 << (width * 8)) - 1
        };
        let source = (instruction >> 16) & 31;
        let destination = instruction & 31;
        let address = self
            .engine
            .reg(Self::base_register((instruction >> 5) & 31))?;
        let old = self.read_width(address, width)?;
        let value = self.general(source, mask)?;
        if cas {
            if old == value {
                self.write_width(self.general(destination, mask)?, address, width)?;
            }
            if source != 31 {
                self.engine.set_reg(Reg::X(source as u8), old)?;
            }
        } else {
            let updated = if swp {
                value
            } else {
                atomic_op((instruction >> 12) & 7, old, value, width, mask)
            };
            self.write_width(updated, address, width)?;
            if destination != 31 {
                self.engine.set_reg(Reg::X(destination as u8), old)?;
            }
        }
        Ok(true)
    }
}

fn atomic_op(opc: u32, old: u64, value: u64, width: u64, mask: u64) -> u64 {
    let signed = |raw: u64| {
        let shift = 64 - (width * 8) as u32;
        ((raw << shift) as i64) >> shift
    };
    match opc {
        0 => old.wrapping_add(value) & mask,
        1 => (old & !value) & mask,
        2 => (old ^ value) & mask,
        3 => (old | value) & mask,
        4 => {
            if signed(old) >= signed(value) {
                old
            } else {
                value
            }
        }
        5 => {
            if signed(old) <= signed(value) {
                old
            } else {
                value
            }
        }
        6 => old.max(value),
        _ => old.min(value),
    }
}

/// Maps the stubs AppleMediaServices calls through its shared-cache tables.
fn map_shared_cache_tables(engine: &Engine, profile: &Profile) -> Result<()> {
    let mut mapped = HashSet::new();
    for (table, functions) in [(&profile.functions, true), (&profile.slots, false)] {
        let mut entries: Vec<_> = table.iter().collect();
        entries.sort();
        for (&address, &target) in entries {
            let last = guest_add(address, if functions { 15 } else { 7 })?;
            for page in [address & !4095, last & !4095] {
                if mapped.insert(page) {
                    engine.map(page, 4096)?;
                }
            }
            if functions {
                // ldr x16, #8; br x16; .quad target
                let mut stub = 0x5800_0050u32.to_le_bytes().to_vec();
                stub.extend_from_slice(&0xd61f_0200u32.to_le_bytes());
                stub.extend_from_slice(&target.to_le_bytes());
                engine.write(address, &stub)?;
            } else {
                engine.write_u64(address, target)?;
            }
        }
    }
    Ok(())
}

/// Keeps machines from owning each other: callouts hold weak references.
pub(crate) fn weak(machine: &Rc<Machine>) -> Weak<Machine> {
    Rc::downgrade(machine)
}
