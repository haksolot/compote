//! A debugserver with a made-up app in it: the segments of a Mach-O executable in memory, one
//! thread, and a processor that goes straight from an instruction to the next. Enough for the
//! real lldb to connect, break, read variables, step and leave.

use std::collections::BTreeSet;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

/// Where the app is loaded, past where it is linked.
const SLIDE: u64 = 0x4000;
const STACK: u64 = 0x1_6000_0000;
const STACK_SIZE: u64 = 0x1_0000;
/// Every byte of the stack: what the variables of the app hold.
pub const FILL: u8 = 0x2a;
const THREAD: &str = "a1";

struct Segment {
    name: String,
    address: u64,
    size: u64,
    bytes: Vec<u8>,
    protection: u32,
}

pub struct App {
    path: String,
    uuid: String,
    segments: Vec<Segment>,
    header: (u32, u32, u32),
    /// x0 to x28, fp, lr, sp, pc.
    registers: [u64; 33],
    breakpoints: BTreeSet<u64>,
}

/// What lldb did.
#[derive(Debug, Default)]
pub struct Seen {
    pub breakpoints: Vec<u64>,
    pub detached: bool,
    pub killed: bool,
    pub packets: Vec<String>,
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn number(text: &str) -> u64 {
    u64::from_str_radix(text, 16).unwrap()
}

impl App {
    /// The app of the 64-bit Mach-O `file`, stopped at `entry` and called from `caller`, both
    /// addresses as linked.
    pub fn new(path: &str, file: &[u8], entry: u64, caller: u64) -> Self {
        let mut segments = Vec::new();
        let mut uuid = String::new();
        let mut at = 32;
        for _ in 0..word(file, 16) {
            match word(file, at) {
                0x19 => {
                    let name = &file[at + 8..at + 24];
                    let name = String::from_utf8_lossy(name);
                    let (offset, length) = (long(file, at + 40), long(file, at + 48));
                    segments.push(Segment {
                        name: name.trim_end_matches('\0').to_owned(),
                        address: long(file, at + 24),
                        size: long(file, at + 32),
                        bytes: file[offset as usize..(offset + length) as usize].to_vec(),
                        protection: word(file, at + 60),
                    });
                }
                0x1b => {
                    let id = hex(&file[at + 8..at + 24]).to_uppercase();
                    let parts = [0..8, 8..12, 12..16, 16..20, 20..32].map(|r| &id[r]);
                    uuid = parts.join("-");
                }
                _ => {}
            }
            at += word(file, at + 4) as usize;
        }
        let mut registers = [0; 33];
        registers[29] = STACK + STACK_SIZE - 0x100;
        registers[30] = caller + SLIDE;
        registers[31] = STACK + STACK_SIZE - 0x200;
        registers[32] = entry + SLIDE;
        Self {
            path: path.to_owned(),
            uuid,
            segments,
            header: (word(file, 4), word(file, 8), word(file, 12)),
            registers,
            breakpoints: BTreeSet::new(),
        }
    }

    fn byte(&self, address: u64) -> Option<u8> {
        if (STACK..STACK + STACK_SIZE).contains(&address) {
            return Some(FILL);
        }
        let segment = self.segments.iter().find(|s| {
            let start = s.address + SLIDE;
            s.protection != 0 && (start..start + s.size).contains(&address)
        })?;
        let at = (address - segment.address - SLIDE) as usize;
        Some(segment.bytes.get(at).copied().unwrap_or(0))
    }

    fn read(&self, range: &str) -> Vec<u8> {
        let (address, size) = range.split_once(',').unwrap();
        let address = number(address);
        (address..address.saturating_add(number(size)))
            .map_while(|a| self.byte(a))
            .collect()
    }

    fn stop(&self, reason: &str) -> String {
        let pc = hex(&self.registers[32].to_le_bytes());
        format!("T05thread:{THREAD};threads:{THREAD};20:{pc};reason:{reason};")
    }

    fn library(&self) -> String {
        let base = self.segments.iter().find(|s| s.name == "__TEXT").unwrap();
        let segments: Vec<_> = self
            .segments
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name, "vmaddr": s.address, "vmsize": s.size, "fileoff": 0,
                    "filesize": s.bytes.len(), "maxprot": s.protection,
                })
            })
            .collect();
        let (cpu, subtype, kind) = self.header;
        let image = serde_json::json!({
            "load_address": base.address + SLIDE,
            "mod_date": 0,
            "pathname": self.path,
            "uuid": self.uuid,
            "min_version_os_name": "ios",
            "min_version_os_sdk": "17.0",
            "mach_header": {
                "magic": 0xfeed_facf_u32, "cputype": cpu, "cpusubtype": subtype,
                "filetype": kind, "flags": 0,
            },
            "segments": segments,
        });
        // '}' is escaped in both directions.
        let json = serde_json::json!({ "images": [image] }).to_string();
        json.replace('}', "}]")
    }

    fn region(&self, address: u64) -> String {
        let regions = self
            .segments
            .iter()
            .filter(|s| s.protection != 0)
            .map(|s| (s.address + SLIDE, s.size, s.protection))
            .chain([(STACK, STACK_SIZE, 3)]);
        for (start, size, protection) in regions.clone() {
            if (start..start + size).contains(&address) {
                let letters = [(1, 'r'), (2, 'w'), (4, 'x')];
                let letters: String = letters
                    .into_iter()
                    .filter(|(bit, _)| protection & bit != 0)
                    .map(|(_, letter)| letter)
                    .collect();
                return format!("start:{start:x};size:{size:x};permissions:{letters};");
            }
        }
        let next = regions.map(|r| r.0).filter(|s| *s > address).min();
        let size = next.unwrap_or(u64::MAX) - address;
        format!("start:{address:x};size:{size:x};")
    }

    /// The answer to `packet`; "" for one this debugserver doesn't know.
    fn answer(&mut self, packet: &str) -> String {
        let bare = packet.split(";thread:").next().unwrap();
        if let Some(index) = packet.strip_prefix("qRegisterInfo") {
            let index = number(index) as usize;
            let (name, role) = match index {
                0..=7 => (format!("x{index}"), format!("generic:arg{};", index + 1)),
                8..=28 => (format!("x{index}"), String::new()),
                29 => ("fp".into(), "generic:fp;".into()),
                30 => ("lr".into(), "generic:ra;".into()),
                31 => ("sp".into(), "generic:sp;".into()),
                32 => ("pc".into(), "generic:pc;".into()),
                _ => return "E45".into(),
            };
            return format!(
                "name:{name};bitsize:64;offset:{};encoding:uint;format:hex;set:General Purpose Registers;ehframe:{index};dwarf:{index};{role}",
                index * 8
            );
        }
        if let Some(range) = packet.strip_prefix('x') {
            // Only its probe: lldb then reads with m.
            return if range == "0,0" {
                String::new()
            } else {
                "E01".into()
            };
        }
        if let Some(range) = packet.strip_prefix('m') {
            let bytes = self.read(range);
            return if bytes.is_empty() {
                "E08".into()
            } else {
                hex(&bytes)
            };
        }
        if let Some(register) = bare.strip_prefix('p') {
            return hex(&self.registers[number(register) as usize].to_le_bytes());
        }
        if let Some(write) = bare.strip_prefix('P') {
            let (register, value) = write.split_once('=').unwrap();
            self.registers[number(register) as usize] = number(value).swap_bytes();
            return "OK".into();
        }
        if let Some(address) = packet.strip_prefix("Z0,") {
            let address = number(address.split(',').next().unwrap());
            self.breakpoints.insert(address);
            return "OK".into();
        }
        if let Some(address) = packet.strip_prefix("z0,") {
            let address = number(address.split(',').next().unwrap());
            self.breakpoints.remove(&address);
            return "OK".into();
        }
        if let Some(address) = packet.strip_prefix("qMemoryRegionInfo:") {
            return self.region(number(address));
        }
        if let Some(which) = packet.strip_prefix("jGetLoadedDynamicLibrariesInfos:") {
            // Without a question, lldb asks whether this is known.
            return if which.is_empty() {
                "OK".into()
            } else {
                self.library()
            };
        }
        match packet.split(':').next().unwrap() {
            "QStartNoAckMode" | "QThreadSuffixSupported" | "QListThreadsInStopReply"
            | "QEnableErrorStrings" => "OK".into(),
            "qSupported" => "PacketSize=20000;".into(),
            "vCont?" => "vCont;c;s".into(),
            "qHostInfo" => {
                "cputype:16777228;cpusubtype:2;ostype:ios;vendor:apple;endian:little;ptrsize:8;os_version:27.3;".into()
            }
            "qProcessInfo" => {
                "pid:1f4;parent-pid:1;cputype:100000c;cpusubtype:0;ptrsize:8;ostype:ios;vendor:apple;endian:little;".into()
            }
            "qC" => format!("QC{THREAD}"),
            "?" => self.stop("signal"),
            "qfThreadInfo" => format!("m{THREAD}"),
            "qsThreadInfo" => "l".into(),
            _ => String::new(),
        }
    }

    /// Runs, as `packet` says, to a breakpoint, one instruction, or for ever.
    fn run(&mut self, packet: &str) -> Option<String> {
        let pc = self.registers[32];
        if packet.starts_with("vCont;s") || packet.starts_with('s') {
            self.registers[32] = pc + 4;
            return Some(self.stop("trace"));
        }
        let caller = self.registers[30];
        if self.breakpoints.contains(&caller) && !self.breakpoints.contains(&pc) {
            // A function lldb calls: it returns 0.
            self.registers[0] = 0;
            self.registers[32] = caller;
            return Some(self.stop("breakpoint"));
        }
        let next = self.breakpoints.range(pc + 1..).next()?;
        self.registers[32] = *next;
        Some(self.stop("breakpoint"))
    }

    /// Answers lldb until it hangs up. The app prints `printed` each time it runs.
    pub async fn serve(
        mut self,
        mut stream: DuplexStream,
        mut output: DuplexStream,
        printed: &str,
    ) -> Seen {
        let mut seen = Seen::default();
        let mut acks = true;
        loop {
            let mut packet = Vec::new();
            let interrupted = loop {
                let Ok(byte) = stream.read_u8().await else {
                    return seen;
                };
                match byte {
                    b'#' => break false,
                    b'$' => packet.clear(),
                    3 => break true,
                    b'+' if packet.is_empty() => {}
                    byte => packet.push(byte),
                }
            };
            let answer = if interrupted {
                Some(self.stop("signal"))
            } else {
                stream.read_exact(&mut [0; 2]).await.unwrap();
                let packet = String::from_utf8_lossy(&packet).into_owned();
                seen.packets.push(packet.clone());
                match packet.as_str() {
                    "D" => {
                        seen.detached = true;
                        Some("OK".into())
                    }
                    "k" => {
                        seen.killed = true;
                        Some("X09".into())
                    }
                    p if p.starts_with("vCont;") || p == "c" || p == "s" => {
                        // From another connection than debugserver's, as on a device.
                        output.write_all(printed.as_bytes()).await.unwrap();
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        self.run(p)
                    }
                    p => {
                        if let Some(address) = p.strip_prefix("Z0,") {
                            let address = number(address.split(',').next().unwrap());
                            seen.breakpoints.push(address - SLIDE);
                        }
                        Some(self.answer(p))
                    }
                }
            };
            let ack = if acks && !interrupted { "+" } else { "" };
            acks &= seen.packets.last().is_none_or(|p| p != "QStartNoAckMode");
            let Some(answer) = answer else { continue };
            let sum = answer.bytes().fold(0u8, |sum, b| sum.wrapping_add(b));
            let answer = format!("{ack}${answer}#{sum:02x}");
            if stream.write_all(answer.as_bytes()).await.is_err() {
                return seen;
            }
        }
    }
}
