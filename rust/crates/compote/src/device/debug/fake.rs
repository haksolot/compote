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

/// Made-up libraries of iOS, in a shared cache: one table of names for all of them.
pub struct Libraries {
    bytes: Vec<u8>,
    images: Vec<serde_json::Value>,
}

/// Where the shared cache is linked.
const CACHE: u64 = 0x1_8000_0000;
const CACHE_ID: &str = "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0";
/// The size of a library's code, of which only the header is written.
const CODE: u64 = 0x4000;

impl Libraries {
    /// `count` libraries with `symbols` functions each, `fake_<library>_<function>`.
    pub fn new(count: usize, symbols: usize) -> Self {
        let (linkedit, entry) = (count as u64 * CODE, 16);
        let names_at = linkedit + (count * symbols * entry) as u64;
        let (mut code, mut table, mut names) = (Vec::new(), Vec::new(), vec![0u8]);
        for library in 0..count {
            for symbol in 0..symbols {
                table.extend_from_slice(&(names.len() as u32).to_le_bytes());
                // Defined in the first section, and exported.
                table.extend_from_slice(&[0x0f, 1, 0, 0]);
                let address = CACHE + library as u64 * CODE + 0x1000 + 4 * symbol as u64 % 0x3000;
                table.extend_from_slice(&address.to_le_bytes());
                names.extend_from_slice(format!("_fake_{library}_{symbol}\0").as_bytes());
            }
        }
        // Whole pages, as every segment.
        let size = (names_at + names.len() as u64 - linkedit).next_multiple_of(CODE);
        let mut images = Vec::new();
        for library in 0..count {
            let text = CACHE + library as u64 * CODE;
            let mut commands = Vec::new();
            let mut segment = |name: &str, address: u64, size: u64, offset: u64, sections: u32| {
                commands.extend_from_slice(&0x19u32.to_le_bytes());
                commands.extend_from_slice(&(72 + 80 * sections).to_le_bytes());
                commands.extend_from_slice(&padded(name));
                for value in [address, size, offset, size] {
                    commands.extend_from_slice(&value.to_le_bytes());
                }
                let protection = if sections > 0 { 5u32 } else { 1 };
                for value in [protection, protection, sections, 0] {
                    commands.extend_from_slice(&value.to_le_bytes());
                }
                if sections > 0 {
                    commands.extend_from_slice(&padded("__text"));
                    commands.extend_from_slice(&padded(name));
                    commands.extend_from_slice(&(address + 0x1000).to_le_bytes());
                    commands.extend_from_slice(&(size - 0x1000).to_le_bytes());
                    for value in [offset as u32 + 0x1000, 2, 0, 0, 0x8000_0400, 0, 0, 0] {
                        commands.extend_from_slice(&value.to_le_bytes());
                    }
                }
            };
            segment("__TEXT", text, CODE, text - CACHE, 1);
            segment("__LINKEDIT", CACHE + linkedit, size, linkedit, 0);
            let first = (library * symbols) as u32;
            let table_at = linkedit as u32 + first * entry as u32;
            for value in [
                2,
                24,
                table_at,
                symbols as u32,
                names_at as u32,
                names.len() as u32,
            ] {
                commands.extend_from_slice(&value.to_le_bytes());
            }
            let mut id = [0x11u8; 16];
            id[..4].copy_from_slice(&(library as u32).to_le_bytes());
            commands.extend_from_slice(&[0x1b, 0, 0, 0, 24, 0, 0, 0]);
            commands.extend_from_slice(&id);
            for value in [0x32u32, 24, 2, 0x1b_0300, 0x1b_0300, 0] {
                commands.extend_from_slice(&value.to_le_bytes());
            }
            // A dylib, in the shared cache.
            let header = [
                0xfeed_facf_u32,
                0x100_000c,
                0,
                6,
                5,
                commands.len() as u32,
                0x8000_0000,
                0,
            ];
            let mut bytes: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
            bytes.extend_from_slice(&commands);
            bytes.resize(CODE as usize, 0);
            code.extend_from_slice(&bytes);
            let path = match library {
                0 => "/usr/lib/libSystem.B.dylib".to_owned(),
                n => format!("/System/Library/Frameworks/Fake{n}.framework/Fake{n}"),
            };
            images.push(serde_json::json!({
                "load_address": text + SLIDE, "mod_date": 0, "pathname": path,
                "uuid": dashed(&id),
                "min_version_os_name": "ios", "min_version_os_sdk": "27.3",
                "mach_header": {
                    "magic": 0xfeed_facf_u32, "cputype": 0x100_000c, "cpusubtype": 0,
                    "filetype": 6, "flags": 0,
                },
                "segments": [
                    { "name": "__TEXT", "vmaddr": text, "vmsize": CODE, "fileoff": text - CACHE,
                      "filesize": CODE, "maxprot": 5 },
                    { "name": "__LINKEDIT", "vmaddr": CACHE + linkedit, "vmsize": size,
                      "fileoff": linkedit, "filesize": size, "maxprot": 1 },
                ],
            }));
        }
        let mut bytes = [code, table, names].concat();
        bytes.resize((linkedit + size) as usize, 0);
        Self { bytes, images }
    }
}

fn padded(name: &str) -> [u8; 16] {
    let mut padded = [0; 16];
    padded[..name.len()].copy_from_slice(name.as_bytes());
    padded
}

fn dashed(id: &[u8]) -> String {
    let id = hex(id).to_uppercase();
    [0..8, 8..12, 12..16, 16..20, 20..32]
        .map(|r| &id[r])
        .join("-")
}

pub struct App {
    /// iOS's own, if any.
    pub libraries: Option<Libraries>,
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
    /// How many times it read the libraries of iOS.
    pub library_reads: usize,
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

fn escaped(bytes: &[u8]) -> Vec<u8> {
    let special = |byte: u8| matches!(byte, b'#' | b'$' | b'}' | b'*');
    let escape = |&byte: &u8| match special(byte) {
        true => vec![b'}', byte ^ 0x20],
        false => vec![byte],
    };
    bytes.iter().flat_map(escape).collect()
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
                    uuid = dashed(&file[at + 8..at + 24]);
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
            libraries: None,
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
        if let Some(libraries) = &self.libraries
            && let Some(from) = address.checked_sub(CACHE + SLIDE)
            && let Some(bytes) = libraries.bytes.get(from as usize..)
        {
            return bytes[..bytes.len().min(number(size) as usize)].to_vec();
        }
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
        let others = self.libraries.iter().flat_map(|l| &l.images).cloned();
        let images: Vec<_> = std::iter::once(image).chain(others).collect();
        let json = serde_json::json!({ "images": images }).to_string();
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
            "jGetSharedCacheInfo" => format!("{{\"shared_cache_uuid\":\"{CACHE_ID}\"}}]"),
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
            let last = seen.packets.last().filter(|_| !interrupted);
            let range = last.and_then(|p| p.strip_prefix(['x', 'm']));
            let address = range.and_then(|r| r.split(',').next()).map_or(0, number);
            let size = self.libraries.as_ref().map_or(0, |l| l.bytes.len() as u64);
            let inside = (CACHE + SLIDE..CACHE + SLIDE + size).contains(&address);
            seen.library_reads += usize::from(inside);
            let answer = match last.and_then(|p| p.strip_prefix('x')) {
                Some("0,0") => b"OK".to_vec(),
                Some(range) => match self.read(range) {
                    bytes if bytes.is_empty() => b"E80".to_vec(),
                    bytes => escaped(&bytes),
                },
                None => answer.into_bytes(),
            };
            let sum = answer.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
            let mut framed = format!("{ack}$").into_bytes();
            framed.extend_from_slice(&answer);
            framed.extend_from_slice(format!("#{sum:02x}").as_bytes());
            if stream.write_all(&framed).await.is_err() {
                return seen;
            }
        }
    }
}
