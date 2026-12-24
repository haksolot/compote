//! A Unicorn ARM64 engine with the few operations the guest machines need.

use unicorn_engine::{Arch, Mode, Prot, RegisterARM64, Unicorn, uc_error};

use crate::error::{Error, Result, guest_add, require};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reg {
    X(u8),
    Sp,
    Pc,
}

pub(crate) const LR: Reg = Reg::X(30);
pub(crate) const X0: Reg = Reg::X(0);

/// `brk #0`, where a top-level call returns.
const BRK0: u32 = 0xd420_0000;
/// `ret`, the body of every service stub: the code hook runs the service first.
const RET: u32 = 0xd65f_03c0;

fn unicorn_error(error: uc_error) -> Error {
    Error::new(format!("Unicorn: {error:?}"))
}

/// Cheap to clone: every clone drives the same engine.
#[derive(Clone)]
pub(crate) struct Engine {
    uc: Unicorn<'static, ()>,
}

impl Engine {
    pub fn new() -> Result<Self> {
        let mut uc = Unicorn::new(Arch::ARM64, Mode::ARM).map_err(unicorn_error)?;
        // ARMv8 "max" CPU: the guest code uses LSE, LRCPC and SHA3 instructions.
        uc.ctl_set_cpu_model(unicorn_engine::Arm64CpuModel::MAX as i32)
            .map_err(unicorn_error)?;
        // Four engines per context: keep each translation buffer small.
        // UC_CTL_WRITE(UC_CTL_TCG_BUFFER_SIZE, 1)
        let control = unicorn_engine::ControlType(
            (1 << 30) | (1 << 26) | unicorn_engine::ControlType::TCG_BUFFER_SIZE.0,
        );
        let code = unsafe { unicorn_engine::uc_ctl(uc.get_handle(), control, 4u32 << 20) };
        if code != uc_error::OK {
            return Err(unicorn_error(code));
        }
        // Querying the page size makes Unicorn finish its lazy setup after uc_ctl.
        let page = uc
            .query(unicorn_engine::Query::PAGE_SIZE)
            .map_err(unicorn_error)?;
        require(
            page != 0 && 4096 % page == 0,
            "Unicorn page size does not divide 4096",
        )?;
        Ok(Self { uc })
    }

    fn handle(&self) -> Unicorn<'static, ()> {
        self.uc.clone()
    }

    pub fn map(&self, address: u64, size: u64) -> Result<()> {
        require(size > 0 && size <= 1 << 30, "Invalid guest mapping size")?;
        self.handle()
            .mem_map(address, size, Prot::ALL)
            .map_err(unicorn_error)
    }

    pub fn read(&self, address: u64, size: u64) -> Result<Vec<u8>> {
        require(size <= 64 << 20, "Guest transfer exceeds 64 MiB")?;
        if size == 0 {
            return Ok(vec![]);
        }
        guest_add(address, size - 1)?;
        let mut data = vec![0; size as usize];
        self.uc
            .mem_read(address, &mut data)
            .map_err(unicorn_error)?;
        Ok(data)
    }

    pub fn write(&self, address: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        require(data.len() <= 64 << 20, "Guest transfer exceeds 64 MiB")?;
        guest_add(address, data.len() as u64 - 1)?;
        self.handle()
            .mem_write(address, data)
            .map_err(unicorn_error)
    }

    pub fn read_u8(&self, address: u64) -> Result<u8> {
        Ok(self.read(address, 1)?[0])
    }

    pub fn read_u16(&self, address: u64) -> Result<u16> {
        Ok(u16::from_le_bytes(
            self.read(address, 2)?.try_into().unwrap(),
        ))
    }

    pub fn read_u32(&self, address: u64) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.read(address, 4)?.try_into().unwrap(),
        ))
    }

    pub fn read_u64(&self, address: u64) -> Result<u64> {
        Ok(u64::from_le_bytes(
            self.read(address, 8)?.try_into().unwrap(),
        ))
    }

    pub fn write_u8(&self, address: u64, value: u8) -> Result<()> {
        self.write(address, &[value])
    }

    pub fn write_u16(&self, address: u64, value: u16) -> Result<()> {
        self.write(address, &value.to_le_bytes())
    }

    pub fn write_u32(&self, address: u64, value: u32) -> Result<()> {
        self.write(address, &value.to_le_bytes())
    }

    pub fn write_u64(&self, address: u64, value: u64) -> Result<()> {
        self.write(address, &value.to_le_bytes())
    }

    fn register_id(reg: Reg) -> Result<i32> {
        Ok(match reg {
            Reg::X(index) => {
                require(index <= 30, "Invalid guest register")?;
                match index {
                    29 => RegisterARM64::X29 as i32,
                    30 => RegisterARM64::X30 as i32,
                    _ => RegisterARM64::X0 as i32 + i32::from(index),
                }
            }
            Reg::Sp => RegisterARM64::SP as i32,
            Reg::Pc => RegisterARM64::PC as i32,
        })
    }

    pub fn reg(&self, reg: Reg) -> Result<u64> {
        self.uc
            .reg_read(Self::register_id(reg)?)
            .map_err(unicorn_error)
    }

    pub fn set_reg(&self, reg: Reg, value: u64) -> Result<()> {
        self.handle()
            .reg_write(Self::register_id(reg)?, value)
            .map_err(unicorn_error)
    }

    pub fn vector(&self, index: u32) -> Result<[u8; 16]> {
        require(index < 32, "Invalid guest vector register")?;
        let value = self
            .uc
            .reg_read_long(RegisterARM64::V0 as i32 + index as i32)
            .map_err(unicorn_error)?;
        require(value.len() == 16, "Invalid vector register width")?;
        Ok(value[..].try_into().unwrap())
    }

    pub fn set_vector(&self, index: u32, value: [u8; 16]) -> Result<()> {
        require(index < 32, "Invalid guest vector register")?;
        self.uc
            .reg_write_long(RegisterARM64::V0 as i32 + index as i32, &value)
            .map_err(unicorn_error)
    }

    pub fn write_return_trap(&self, address: u64) -> Result<()> {
        self.write_u32(address, BRK0)
    }

    pub fn install_service_stub(&self, address: u64) -> Result<()> {
        self.write_u32(address, RET)
    }

    /// Runs `handler` before each instruction in `begin..end`, where the service stubs are.
    pub fn hook_services(
        &self,
        begin: u64,
        end: u64,
        mut handler: impl FnMut(u64) + 'static,
    ) -> Result<()> {
        require(begin < end, "Invalid guest service range")?;
        self.handle()
            .add_code_hook(begin, end - 1, move |_, address, _| handler(address))
            .map(|_| ())
            .map_err(unicorn_error)
    }

    pub fn start(
        &self,
        begin: u64,
        until: u64,
        timeout_us: u64,
    ) -> std::result::Result<(), uc_error> {
        self.handle().emu_start(begin, until, timeout_us, 0)
    }

    pub fn stop(&self) {
        let _ = self.handle().emu_stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apple's code isn't there on CI: this shows that Unicorn can write and run code on each
    /// system, which macOS on Apple silicon only allows in its own way.
    #[test]
    fn it_runs_arm64_code() {
        let engine = Engine::new().unwrap();
        engine.map(0x1000, 0x1000).unwrap();
        // mov x0, #6; mov x1, #7; mul x0, x0, x1
        for (index, code) in [0xd280_00c0, 0xd280_00e1, 0x9b01_7c00]
            .into_iter()
            .enumerate()
        {
            engine.write_u32(0x1000 + 4 * index as u64, code).unwrap();
        }
        engine.start(0x1000, 0x100c, 1_000_000).unwrap();
        assert_eq!(engine.reg(X0).unwrap(), 42);
    }
}
