use super::{HEAP_SIZE, Services};
use crate::engine::{LR, Reg, X0};
use crate::error::{Error, Result, bail, guest_add};

const SC_PAGE_SIZE: i32 = 29;
const SC_NPROCESSORS_CONF: i32 = 57;
const SC_NPROCESSORS_ONLN: i32 = 58;
const SC_PHYS_PAGES: i32 = 200;

impl Services {
    fn random_bytes(&self, count: usize) -> Result<Vec<u8>> {
        let mut data = vec![0; count];
        self.mac.host.random(&mut data)?;
        Ok(data)
    }

    fn random_u32(&self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.random_bytes(4)?.try_into().unwrap(),
        ))
    }

    /// The services that implement Darwin's guest ABI without host Darwin APIs.
    pub(super) fn platform_service(&mut self, name: &str) -> Result<()> {
        match name {
            "returnZero"
            | "_pthread_mutex_init"
            | "_pthread_mutex_destroy"
            | "_pthread_rwlock_rdlock$UNIX2003" => self.result(0)?,
            "returnOne" => self.result(1)?,
            "returnTwo" => self.result(2)?,
            "returnThree" => self.result(3)?,
            "returnFakeHandle" | "returnMinusOne" => self.result(u64::MAX)?,
            "returnUnchanged" => {}
            "abort" => bail!("Guest aborted"),
            "errorPointer" => self.result(self.errno_address)?,
            "kqueue" => self.result(6)?,
            "cfRunLoopRun" => {
                if self.pause_run_loop {
                    self.paused_at_run_loop = true;
                    self.engine.stop();
                } else {
                    self.result(0)?;
                }
            }
            "cfMachPortCreateWithPort" => {
                self.mach_port_callback = self.argument(2)?;
                let context = self.argument(3)?;
                if context != 0 {
                    self.mach_port_info = self.engine.read_u64(guest_add(context, 8)?)?;
                }
                let flag = self.argument(4)?;
                if flag != 0 {
                    self.engine.write_u8(flag, 0)?;
                }
                self.result(u64::MAX)?;
            }
            "cfStringCreate" => {
                let value = self.string(self.argument(1)?)?;
                let known = ["IOPlatformSerialNumber", "IOPlatformUUID", "board-id"]
                    .contains(&value.as_str());
                self.result(if known { u64::MAX } else { 0 })?;
            }
            "cfStringCreateNoCopy" => self.result(self.argument(1)?)?,
            "cfNumberGetValue" => {
                let address = self.argument(2)?;
                if address != 0 {
                    self.engine.write_u32(address, 3_184_554_750)?;
                }
                self.result(1)?;
            }
            "cfStringGetCString" => {
                let address = self.argument(0)?;
                let buffer = self.argument(1)?;
                let capacity = self.argument(2)?;
                if buffer == 0 || capacity == 0 {
                    return self.result(0);
                }
                let text = if address != 0 && address != u64::MAX {
                    self.string(address).unwrap_or_default()
                } else {
                    String::new()
                };
                let mut data = text.into_bytes();
                data.push(0);
                if data.len() as u64 > capacity {
                    return self.result(0);
                }
                self.engine.write(buffer, &data)?;
                self.result(1)?;
            }
            "ioIteratorNext" => {
                self.iterator += 1;
                self.result(self.iterator % 2)?;
            }
            "ioMainPort"
            | "ioServiceOpen"
            | "ioRegistryEntryGetParentEntry"
            | "ioServiceGetMatchingServices" => {
                let index = match name {
                    "ioMainPort" => 1,
                    "ioServiceOpen" => 3,
                    _ => 2,
                };
                let address = self.argument(index)?;
                if name == "ioServiceGetMatchingServices" {
                    self.iterator = 0;
                }
                if address != 0 {
                    let value = match name {
                        "ioMainPort" => 0,
                        "ioServiceOpen" => 7,
                        _ => u32::MAX,
                    };
                    self.engine.write_u32(address, value)?;
                }
                self.result(0)?;
            }
            "compareAndSwap32" => {
                let address = self.argument(2)?;
                let current = self.engine.read_u32(address)?;
                if current == self.argument32(0)? {
                    self.engine.write_u32(address, self.argument32(1)?)?;
                    self.result(1)?;
                } else {
                    self.result(0)?;
                }
            }
            "arc4random" => self.result(u64::from(self.random_u32()?))?,
            "random31" => self.result(u64::from(self.random_u32()? & 0x7fff_ffff))?,
            "arc4randomUniform" => {
                let upper = self.argument32(0)?;
                let value = if upper < 2 {
                    0
                } else {
                    u64::from(self.random_u32()? % upper)
                };
                self.result(value)?;
            }
            "readRandom" => {
                let address = self.argument(0)?;
                let count = self.argument(1)?;
                crate::error::require(count <= 64 << 20, "Guest random request exceeds limit")?;
                self.engine
                    .write(address, &self.random_bytes(count as usize)?)?;
                self.result(0)?;
            }
            "notifyRegisterCheck" | "notifyCheck" | "notifyGetState" => {
                let address = self.argument(1)?;
                if address != 0 {
                    if name == "notifyGetState" {
                        self.engine.write_u64(address, 0)?;
                    } else {
                        self.engine
                            .write_u32(address, u32::from(name == "notifyRegisterCheck"))?;
                    }
                }
                self.result(0)?;
            }
            "auditTokenToAU32" => {
                for (index, value) in [0u32, 0, 0, 0, 0, 123, 100_000, 1].into_iter().enumerate() {
                    let address = self.argument(index + 1)?;
                    if address != 0 {
                        self.engine.write_u32(address, value)?;
                    }
                }
                self.result(0)?;
            }
            "bootstrapLookUp" | "bootstrapCheckIn" => {
                let address = self.argument(2)?;
                let lookup = name == "bootstrapLookUp";
                if address != 0 {
                    self.engine.write_u32(address, if lookup { 0 } else { 1 })?;
                }
                self.result(if lookup { 5 } else { 0 })?;
            }
            "dlopen" => {
                let path = self.string(self.argument(0)?)?;
                let known = path == "/System/Library/PrivateFrameworks/CoreFP.framework/CoreFP";
                self.result(if known { u64::MAX } else { 0 })?;
            }
            "dlsym" => {
                let symbol = self.string(self.argument(1)?)?;
                let address = self
                    .mac
                    .tables
                    .exports
                    .get(&format!("_{symbol}"))
                    .copied()
                    .unwrap_or(0);
                self.result(address)?;
            }
            "currentTime" | "clockGetCalendarMicrotime" | "gettimeofday" => {
                self.time_service(name)?
            }
            "gethostuuid" => {
                let address = self.argument(0)?;
                if address != 0 {
                    self.engine.write(address, &self.host_uuid)?;
                }
                self.result(0)?;
            }
            "objcMsgSend" => {
                let known = self.string(self.argument(1)?)? == "objectForKey:";
                self.result(if known { u64::MAX } else { 0 })?;
            }
            "sysctlbyname" => self.sysctl_service()?,
            "sysconf" => {
                let value = match self.signed_argument32(0)? {
                    SC_PAGE_SIZE => 4096,
                    SC_NPROCESSORS_CONF | SC_NPROCESSORS_ONLN => 1,
                    SC_PHYS_PAGES => HEAP_SIZE / 4096,
                    _ => u64::MAX,
                };
                self.result(value)?;
            }
            "pthreadOnce" | "dispatchOnce" => self.once(name)?,
            "callbackComplete" => {
                let address = self
                    .callback_returns
                    .pop()
                    .ok_or_else(|| Error::new("Guest callback has no return address"))?;
                self.engine.set_reg(LR, address)?;
                self.result(0)?;
            }
            _ => bail!("Guest called unsupported import {name}"),
        }
        Ok(())
    }

    fn time_service(&mut self, name: &str) -> Result<()> {
        let now = self.mac.host.time();
        let seconds = now.as_secs();
        let microseconds = now.subsec_micros().min(999_999);
        let address = self.argument(0)?;
        match name {
            "currentTime" => {
                if address != 0 {
                    self.engine.write_u64(address, seconds)?;
                }
                self.result(seconds)
            }
            "clockGetCalendarMicrotime" => {
                if address != 0 {
                    self.engine.write_u32(address, seconds as u32)?;
                }
                let micro = self.argument(1)?;
                if micro != 0 {
                    self.engine.write_u32(micro, microseconds)?;
                }
                self.result(0)
            }
            _ => {
                if address != 0 {
                    let mut value = seconds.to_le_bytes().to_vec();
                    value.extend_from_slice(&microseconds.to_le_bytes());
                    value.extend_from_slice(&[0; 4]);
                    self.engine.write(address, &value)?;
                }
                let zone = self.argument(1)?;
                if zone != 0 {
                    self.engine.write_u64(zone, 0)?;
                }
                self.result(0)
            }
        }
    }

    fn sysctl_service(&mut self) -> Result<()> {
        let name = self.string(self.argument(0)?)?;
        let output = self.argument(1)?;
        let length = self.argument(2)?;
        let value: Vec<u8> = match name.as_str() {
            "kern.monotonicclock"
            | "hw.ncpu"
            | "hw.logicalcpu"
            | "hw.physicalcpu"
            | "hw.optional.arm64" => 1u32.to_le_bytes().to_vec(),
            "hw.memsize" => (8u64 << 30).to_le_bytes().to_vec(),
            "hw.machine" => b"arm64\0".to_vec(),
            other => match self.mac.tables.sysctls.get(other) {
                Some(text) => {
                    let mut bytes = text.as_bytes().to_vec();
                    bytes.push(0);
                    bytes
                }
                None => return self.result(u64::MAX),
            },
        };
        if length != 0 {
            if output != 0 {
                if self.engine.read_u64(length)? < value.len() as u64 {
                    return self.result(u64::MAX);
                }
                self.engine.write(output, &value)?;
            }
            self.engine.write_u64(length, value.len() as u64)?;
        }
        self.result(0)
    }

    fn once(&mut self, name: &str) -> Result<()> {
        let predicate = self.argument(0)?;
        let block = self.argument(1)?;
        let value = self.engine.read_u64(predicate)?;
        let target = if name == "pthreadOnce" {
            if value == 0 || value == 0x4f4e_4345 {
                return self.result(0);
            }
            self.engine.write_u64(predicate, 0x4f4e_4345)?;
            block
        } else {
            if value == u64::MAX {
                return self.result(0);
            }
            self.engine.write_u64(predicate, u64::MAX)?;
            let target = self.engine.read_u64(guest_add(block, 16)?)?;
            self.engine.set_reg(X0, block)?;
            target
        };
        self.callback_returns.push(self.engine.reg(LR)?);
        let completion = *self
            .symbols
            .get("callback.complete")
            .ok_or_else(|| Error::new("Missing callback completion"))?;
        self.engine.set_reg(LR, completion)?;
        self.engine.set_reg(Reg::Pc, target)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use compote_adi_protocol::Mac as Tables;

    use super::*;
    use crate::engine::Engine;
    use crate::mac::Mac;

    /// Neither of the recorded runs (tests/recorded.rs) asks for the model of the Mac.
    #[test]
    fn apple_s_code_is_told_the_model_compote_gives() {
        let entries = [
            "startProvisioning",
            "endProvisioning",
            "requestOTP",
            "daemonMain",
            "fairPlayDaemonMain",
            "kernelStart",
            "kernelSetup",
            "kernelInit",
            "kernelMessage",
            "kernelStackProbe",
            "kernelStackProbeValue",
        ];
        let tables = Tables {
            sysctls: [("hw.model".into(), "MacBookPro17,1".into())].into(),
            entries: entries.map(|name| (name.to_owned(), 1)).into(),
            ..Default::default()
        };
        let mac = Rc::new(Mac::new(tables, vec![], Rc::new(crate::System)).unwrap());
        let mut services = Services::new(Engine::new().unwrap(), mac, false).unwrap();
        let name = services.add_data("name", b"hw.model\0").unwrap();
        let output = services.add_data("output", &[0; 32]).unwrap();
        let length = services.add_data("length", &32u64.to_le_bytes()).unwrap();
        for (index, value) in [name, output, length].into_iter().enumerate() {
            services.engine.set_reg(Reg::X(index as u8), value).unwrap();
        }
        services.platform_service("sysctlbyname").unwrap();
        assert_eq!(services.string(output).unwrap(), "MacBookPro17,1");
        assert_eq!(services.engine.read_u64(length).unwrap(), 15);
    }
}
