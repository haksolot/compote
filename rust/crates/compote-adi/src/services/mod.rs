//! The small virtual Darwin the guest sees. Files and pointers here belong to the
//! emulator and are never forwarded to host APIs.

mod aliases;
mod files;
mod kernel;
mod memory;
mod platform;
mod xpc;

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;

use crate::engine::{Engine, Reg, X0};
use crate::error::{Error, Result, guest_add, guest_align, require};
use crate::mac::Mac;

pub(crate) use kernel::IoConnect;

/// Where service stubs and their data live in every guest machine.
pub(crate) use compote_adi_protocol::SERVICES_BASE;
pub(crate) const FAKE_HANDLE: u64 = u64::MAX;
pub(crate) const STATE_PATH: &str = "/var/db/fpsd/adi/adi.pb";

pub(crate) const HEAP_BASE: u64 = 0x4000_0000_0000;
pub(crate) const HEAP_SIZE: u64 = 64 << 20;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Allocation {
    pub size: u64,
    pub reserved: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct XpcObject {
    pub data: Option<Vec<u8>>,
    pub address: u64,
    pub retain_count: u32,
}

/// A service that has to run another guest machine. The hook finishes it after
/// releasing the services, so that machine may call back into this one.
pub(crate) enum Callout {
    IoConnect(IoConnect),
    MachRpc {
        address: u64,
        request: Vec<u8>,
        capacity: usize,
    },
}

pub(crate) struct Services {
    pub engine: Engine,
    pub mac: Rc<Mac>,
    pub pause_run_loop: bool,
    pub paused_at_run_loop: bool,
    pub fault: Option<Error>,
    pub symbols: HashMap<String, u64>,
    /// Guest stub address to the name of the handler `dispatch` runs for it.
    pub entries: HashMap<u64, String>,
    code_cursor: u64,
    data_cursor: u64,
    errno_address: u64,
    pub heap_cursor: u64,
    pub allocations: HashMap<u64, Allocation>,
    pub free_blocks: Vec<Range<u64>>,
    iterator: u64,
    callback_returns: Vec<u64>,
    pub host_uuid: [u8; 16],
    pub files: BTreeMap<String, Vec<u8>>,
    file_path: String,
    file_offset: usize,
    icxs_offset: usize,
    pub xpc_objects: HashMap<u64, XpcObject>,
    next_xpc: u64,
    pub xpc_data: Vec<u8>,
    pub xpc_reply: Vec<u8>,
    pub xpc_replied: bool,
    pub xpc_sync_reply: Option<Vec<u8>>,
    pub xpc_event_handler: u64,
    pub mach_port_callback: u64,
    pub mach_port_info: u64,
    pub mach_message_reply: Vec<u8>,
    aes_service: u64,
    buffer_vtable: u64,
}

impl Services {
    pub fn new(engine: Engine, mac: Rc<Mac>, pause_run_loop: bool) -> Result<Self> {
        engine.map(SERVICES_BASE, 1 << 20)?;
        let symbols = mac.tables.imports.clone().into_iter().collect();
        let mut services = Services {
            engine,
            mac,
            pause_run_loop,
            paused_at_run_loop: false,
            fault: None,
            symbols,
            entries: HashMap::new(),
            code_cursor: SERVICES_BASE + 0x70000,
            data_cursor: SERVICES_BASE + 0x80000,
            errno_address: 0,
            heap_cursor: 0,
            allocations: HashMap::new(),
            free_blocks: vec![],
            iterator: 0,
            callback_returns: vec![],
            host_uuid: [0; 16],
            files: BTreeMap::new(),
            file_path: String::new(),
            file_offset: 0,
            icxs_offset: 0,
            xpc_objects: HashMap::new(),
            next_xpc: 0xffff_0000_0000_0000,
            xpc_data: vec![],
            xpc_reply: vec![],
            xpc_replied: false,
            xpc_sync_reply: None,
            xpc_event_handler: 0,
            mach_port_callback: 0,
            mach_port_info: 0,
            mach_message_reply: vec![],
            aes_service: 0,
            buffer_vtable: 0,
        };
        let imports: Vec<(String, u64)> = services
            .symbols
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (symbol, address) in imports {
            let handler = aliases::handler(&symbol).map_or(symbol.clone(), str::to_string);
            services.entries.insert(address, handler);
            services.engine.install_service_stub(address)?;
        }
        services.errno_address = services.add_data("guest.errno", &[0; 8])?;
        services.add_data(
            "___stack_chk_guard",
            &[0xa5, 0x71, 0x3c, 0xd9, 0x86, 0x42, 0xef, 0x10],
        )?;
        for symbol in [
            "_NDR_record",
            "_kCFAllocatorDefault",
            "_kCFAllocatorNull",
            "_kDADiskDescriptionVolumeUUIDKey",
            "_kIOMasterPortDefault",
        ] {
            services.add_data(symbol, &[0; 8])?;
        }
        // Sorted so the data area's layout does not depend on hash order.
        for (symbol, value) in [
            ("__xpc_error_connection_invalid", 0xffff_1000_0000_0003u64),
            ("__xpc_type_dictionary", 0xffff_1000_0000_0001),
            ("__xpc_type_error", 0xffff_1000_0000_0002),
            ("_kCFBooleanFalse", FAKE_HANDLE),
            ("_kCFBooleanTrue", FAKE_HANDLE),
        ] {
            services.add_data(symbol, &value.to_le_bytes())?;
        }
        services.add_function("callback.complete", "callbackComplete")?;
        Ok(services)
    }

    pub fn add_data(&mut self, name: &str, data: &[u8]) -> Result<u64> {
        let address = if let Some(&existing) = self.symbols.get(name) {
            existing
        } else {
            self.data_cursor = guest_align(self.data_cursor, 8)?;
            require(
                data.len() as u64 <= SERVICES_BASE + (1 << 20) - self.data_cursor,
                "Guest service data area exhausted",
            )?;
            let address = self.data_cursor;
            self.data_cursor += data.len().max(8) as u64;
            self.symbols.insert(name.to_string(), address);
            address
        };
        self.engine.write(address, data)?;
        Ok(address)
    }

    pub fn add_function(&mut self, name: &str, handler: &str) -> Result<u64> {
        if let Some(&address) = self.symbols.get(name) {
            return Ok(address);
        }
        require(
            self.code_cursor + 16 <= SERVICES_BASE + 0x80000,
            "Guest service code area exhausted",
        )?;
        let address = self.code_cursor;
        self.code_cursor += 16;
        self.engine.install_service_stub(address)?;
        self.symbols.insert(name.to_string(), address);
        self.entries.insert(address, handler.to_string());
        Ok(address)
    }

    pub fn argument(&self, index: usize) -> Result<u64> {
        if index < 8 {
            return self.engine.reg(Reg::X(index as u8));
        }
        self.engine.read_u64(guest_add(
            self.engine.reg(Reg::Sp)?,
            ((index - 8) * 8) as u64,
        )?)
    }

    pub fn argument32(&self, index: usize) -> Result<u32> {
        Ok(self.argument(index)? as u32)
    }

    pub fn signed_argument32(&self, index: usize) -> Result<i32> {
        Ok(self.argument32(index)? as i32)
    }

    pub fn result(&self, value: u64) -> Result<()> {
        self.engine.set_reg(X0, value)
    }

    pub fn string(&self, address: u64) -> Result<String> {
        self.bytes_until_zero(address, 4096)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn bytes_until_zero(&self, address: u64, maximum: u64) -> Result<Vec<u8>> {
        let mut data = vec![];
        let mut offset = 0u64;
        while offset < maximum {
            let current = guest_add(address, offset)?;
            let chunk = self
                .engine
                .read(current, (maximum - offset).min(4096 - current % 4096))?;
            if let Some(end) = chunk.iter().position(|&b| b == 0) {
                data.extend_from_slice(&chunk[..end]);
                return Ok(data);
            }
            offset += chunk.len() as u64;
            data.extend_from_slice(&chunk);
        }
        Err(Error::new("Unterminated guest string"))
    }

    pub fn new_xpc_object(&mut self, data: Option<Vec<u8>>) -> u64 {
        self.next_xpc += 1;
        self.xpc_objects.insert(
            self.next_xpc,
            XpcObject {
                data,
                address: 0,
                retain_count: 1,
            },
        );
        self.next_xpc
    }

    /// Runs the service stubbed at `address`; a callout is finished by the caller.
    pub fn dispatch_address(&mut self, address: u64) -> Result<Option<Callout>> {
        let handler = self
            .entries
            .get(&address)
            .cloned()
            .ok_or_else(|| Error::new("Unknown guest service"))?;
        let host = self.mac.host.clone();
        let register = |index| self.engine.reg(Reg::X(index)).unwrap_or_default();
        host.calling(&handler, &register);
        let outcome = self.dispatch(&handler);
        host.called(&|index| self.engine.reg(Reg::X(index)).unwrap_or_default());
        outcome
    }

    pub fn dispatch(&mut self, name: &str) -> Result<Option<Callout>> {
        if let Some(callout) = self.callout(name)? {
            return Ok(Some(callout));
        }
        if self.memory_service(name)?
            || self.kernel_service(name)?
            || self.file_service(name)?
            || self.xpc_service(name)?
        {
            return Ok(None);
        }
        self.platform_service(name)?;
        Ok(None)
    }

    fn callout(&mut self, name: &str) -> Result<Option<Callout>> {
        Ok(match name {
            "ioConnectCallStructMethod" => Some(Callout::IoConnect(self.io_connect_begin()?)),
            "machMsgRPCFromKernel" => {
                let address = self.argument(0)?;
                let count = u64::from(self.argument32(1)?);
                let capacity = u64::from(self.argument32(2)?);
                require(
                    count > 0 && count <= 1 << 20 && capacity <= 1 << 20,
                    "Invalid Mach RPC size",
                )?;
                Some(Callout::MachRpc {
                    address,
                    request: self.engine.read(address, count)?,
                    capacity: capacity as usize,
                })
            }
            _ => None,
        })
    }

    pub fn finish_mach_rpc(&mut self, address: u64, capacity: usize, reply: &[u8]) -> Result<()> {
        require(
            !reply.is_empty() && reply.len() <= capacity,
            "Invalid Mach RPC reply",
        )?;
        self.engine.write(address, reply)?;
        self.result(0)
    }
}
