//! The installed `.app` of an app signed for development, copied off the device with nothing
//! prepared (TASK-3963). No service reads the directory apps are installed in, but the app
//! can read its own: compote launches it, attaches to it as Xcode's debugger does, has it
//! call copyfile(3) from its bundle to the tmp directory of its data container, stops it,
//! and fetches that copy over house_arrest.
//!
//! copyfile takes the whole bundle, frameworks and extensions included: it stops at the
//! first file it can't copy, and says so.
//!
//! On the device this restarts the app and leaves it closed, and writes tmp/compote-fetch,
//! which is removed at the end; a copy cut short leaves it to the next one, or to iOS, which
//! empties tmp by itself.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use idevice::{ReadWrite, RsdService, debug_proxy::DebugProxyClient};

use crate::{
    Link,
    afc::{Afc, local_name},
    consent::Consent,
    container::{Installed, kept_names},
    no_events, usb_tunnel,
};

/// Where the app copies its bundle, in its container.
const COPY: &str = "/tmp/compote-fetch";
/// The launched app is looked at this often, until its main thread waits for events: made to
/// copy while it starts, it could hold a lock that copyfile needs.
const SETTLE: Duration = Duration::from_secs(3);
/// An app still busy after this long, as a game can always be, is made to copy anyway.
const STARTING: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(30);
/// How long the app gets to copy its bundle.
const COPYING: Duration = Duration::from_secs(5 * 60);

/// What `copy_bundle` copied.
#[derive(Debug, PartialEq, Eq)]
pub struct Copied {
    pub path: std::path::PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// The names of the files `compote install --keep-ipa` left on the device.
    pub kept: Vec<String>,
}

impl Link {
    /// Copies the installed `.app` of `bundle_id` into the directory `out`, where it must not
    /// exist yet. Restarts the app, then closes it. The device must be unlocked.
    pub async fn copy_bundle(
        &mut self,
        bundle_id: &str,
        out: &Path,
        consent: &Consent,
    ) -> Result<Copied> {
        let installed = self.installed(bundle_id).await?;
        let name = installed.bundle.rsplit('/').next().unwrap_or_default();
        if local_name(name) != name {
            bail!("{name:?} can't have the same name on this computer");
        }
        let path = out.join(name);
        if path.symlink_metadata().is_ok() {
            bail!("{} already exists", path.display());
        }
        self.ask_to_mount(consent).await?;
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        // Before the app is restarted: an app that isn't signed for development stops here.
        let mut afc = self.container(bundle_id).await?;
        let kept = kept_names(&mut afc).await;
        afc.remove_dir(COPY).await?;

        const NEEDS: &str = "the device must be unlocked, with Developer Mode on";
        self.ensure_ddi(None, consent, no_events)
            .await
            .context(NEEDS)?;
        let launched = self.launch(bundle_id, &[], true, no_events).await;
        let pid = launched.context(NEEDS)?.pid;
        eprintln!("Restarted {name}, to have it copy itself. It will be closed.");
        let copied = self.have_app_copy(pid, &installed).await.with_context(|| {
            format!(
                "having {name} copy itself (if it crashed, compote crashes {bundle_id} shows why)"
            )
        });
        let fetched = match copied {
            Ok(()) => {
                eprintln!("The app copied its bundle. Fetching it...");
                afc.copy_dir(COPY, &path).await
            }
            Err(error) => Err(error),
        };
        let removed = remove(&mut afc).await;
        let (files, bytes) = fetched?;
        removed?;
        Ok(Copied {
            path,
            files,
            bytes,
            kept,
        })
    }

    async fn have_app_copy(&mut self, pid: u32, installed: &Installed) -> Result<()> {
        let (mut handle, mut handshake) = match self {
            Link::Usb(provider) => usb_tunnel(provider).await?,
            Link::Wifi { handle, handshake } => (handle.clone(), handshake.clone()),
        };
        let to = format!("{}{COPY}", installed.data);
        let launched = Instant::now();
        loop {
            tokio::time::sleep(SETTLE).await;
            let proxy = DebugProxyClient::connect_rsd(&mut handle, &mut handshake)
                .await
                .context(
                    "can't reach the debugger service; is the developer disk image mounted?",
                )?;
            let mut debugger = Debugger {
                proxy,
                copying: COPYING,
            };
            let force = launched.elapsed() >= STARTING;
            if debugger.copy(pid, &installed.bundle, &to, force).await? {
                return Ok(());
            }
        }
    }
}

/// Removes the app's copy from its container.
async fn remove(afc: &mut Afc) -> Result<()> {
    afc.remove_dir(COPY)
        .await
        .context("the copy the app made is still in the tmp directory of its container")
}

// MARK: - Debugger

/// copyfile.h: COPYFILE_DATA | COPYFILE_RECURSIVE.
const COPYFILE_FLAGS: u64 = 1 << 3 | 1 << 15;
/// Where the called function returns: in __PAGEZERO, so that the thread stops there.
const RETURN: u64 = 0x1_0000;
/// The largest table or list of load commands read from the app.
const TABLE_LIMIT: u64 = 16 << 20;

/// debugserver, attached to the app, over the GDB remote protocol.
struct Debugger<R: ReadWrite> {
    proxy: DebugProxyClient<R>,
    /// How long a function called in the app gets.
    copying: Duration,
}

/// The numbers of the registers a call uses.
struct Registers {
    arguments: [u32; 4],
    lr: u32,
    sp: u32,
    pc: u32,
}

impl<R: ReadWrite> Debugger<R> {
    /// Has the app `pid` copy the directory `from` to `to`, which must not exist, and closes
    /// it. When its main thread is busy, unless `force`, lets it go on and returns false.
    async fn copy(&mut self, pid: u32, from: &str, to: &str, force: bool) -> Result<bool> {
        let copied = async {
            self.attach(pid).await?;
            let registers = self.registers().await?;
            // The first thread is the main one.
            let threads = self.get("qfThreadInfo").await?;
            let thread = threads
                .strip_prefix('m')
                .and_then(|t| t.split(',').next())
                .with_context(|| format!("no thread in {threads}"))?;
            if !force && !self.waits(&registers, thread).await? {
                self.get("D").await?;
                return Ok(false);
            }
            self.copyfile(from, to, &registers, thread).await?;
            Ok(true)
        }
        .await;
        if !matches!(copied, Ok(false)) {
            // Whatever happened to it, the app isn't left stopped halfway through a call.
            let _ = self.ask("k", Duration::from_secs(5)).await;
        }
        copied
    }

    /// Whether `thread` waits for a message, as the main thread does between two events.
    async fn waits(&mut self, registers: &Registers, thread: &str) -> Result<bool> {
        // Three instructions: the number of the call, the call, the return.
        const TRAP: u64 = 12;
        let trap = self
            .function("/libsystem_kernel.dylib", "_mach_msg2_trap")
            .await;
        // An iOS without it can't be asked: the app had the time to start.
        let Ok(trap) = trap else { return Ok(true) };
        let pc = self.register(registers.pc, thread).await?;
        Ok((trap..trap + TRAP).contains(&pc))
    }

    /// Sends `packet` and returns the answer. "" means debugserver doesn't know it.
    async fn ask(&mut self, packet: &str, timeout: Duration) -> Result<String> {
        let shown: String = packet.chars().take(40).collect();
        let command = idevice::debug_proxy::DebugserverCommand::new(packet.into(), Vec::new());
        let exchange = async {
            let mut answer = self.proxy.send_command(command).await?;
            // What the app prints comes as packets of its own.
            while answer
                .as_deref()
                .is_some_and(|a| a.starts_with('O') && a != "OK")
            {
                answer = self.proxy.read_response().await?;
            }
            anyhow::Ok(answer)
        };
        tokio::time::timeout(timeout, exchange)
            .await
            .map_err(|_| anyhow!("no answer in {} s", timeout.as_secs()))
            .and_then(|answer| answer?.context("not a debugserver packet"))
            .with_context(|| format!("asking the debugger for {shown}"))
    }

    /// `ask`, where an error or an unknown packet is an error.
    async fn get(&mut self, packet: &str) -> Result<String> {
        let answer = self.ask(packet, ANSWER).await?;
        if answer.is_empty() || is_error(&answer) {
            bail!("the debugger refused {packet}: {}", readable(&answer));
        }
        Ok(answer)
    }

    async fn attach(&mut self, pid: u32) -> Result<()> {
        self.get("QStartNoAckMode").await?;
        self.proxy.set_ack_mode(false);
        self.get("QThreadSuffixSupported").await?;
        // Errors with a text; an older debugserver gives numbers only.
        self.ask("QEnableErrorStrings", ANSWER).await?;
        let stopped = self.get(&format!("vAttach;{pid:x}")).await?;
        if !stopped.starts_with(['T', 'S']) {
            bail!("the app can't be attached to: {}", readable(&stopped));
        }
        Ok(())
    }

    async fn copyfile(
        &mut self,
        from: &str,
        to: &str,
        registers: &Registers,
        thread: &str,
    ) -> Result<()> {
        let copyfile = self.function("/libcopyfile.dylib", "_copyfile").await?;
        let errno = self.function("/libsystem_kernel.dylib", "___error").await?;
        // Also takes the thread out of the system call it waits in, which would otherwise
        // write its result over the registers of the call.
        self.get(&format!("QSaveRegisterState;thread:{thread};"))
            .await?;
        // Below what the interrupted function may use without moving sp, and aligned.
        let stack = (self.register(registers.sp, thread).await? - 1024) & !15;

        let paths = [from.as_bytes(), b"\0", to.as_bytes(), b"\0"].concat();
        let memory = number(&self.get(&format!("_M{:x},rw", paths.len())).await?)?;
        let hex = crate::afc::hex(&paths);
        self.get(&format!("M{memory:x},{:x}:{hex}", paths.len()))
            .await?;

        let arguments = [memory, memory + from.len() as u64 + 1, 0, COPYFILE_FLAGS];
        let result = self
            .call(copyfile, arguments, stack, registers, thread)
            .await
            .context("having the app copy its bundle")?;
        if result as i32 != 0 {
            let at = self.call(errno, [0; 4], stack, registers, thread).await?;
            let code = self.memory(at, 4).await?;
            let code = i32::from_le_bytes(code[..].try_into()?);
            bail!(
                "the app couldn't copy its bundle: errno {code} (1 or 13: refused by iOS, 28: no space left)"
            );
        }
        Ok(())
    }

    /// Calls `function` on `thread` and returns what it returns.
    async fn call(
        &mut self,
        function: u64,
        arguments: [u64; 4],
        stack: u64,
        registers: &Registers,
        thread: &str,
    ) -> Result<u64> {
        let values = registers.arguments.into_iter().zip(arguments);
        for (register, value) in values.chain([
            (registers.lr, RETURN),
            (registers.sp, stack),
            (registers.pc, function),
        ]) {
            let value = crate::afc::hex(&value.to_le_bytes());
            self.get(&format!("P{register:x}={value};thread:{thread};"))
                .await?;
        }
        let stopped = match self.ask("c", self.copying).await {
            Ok(stopped) => stopped,
            Err(error) => {
                // debugserver obeys nothing else while the app runs, and answers that it stopped.
                let _ = self.proxy.send_raw(b"\x03").await;
                let _ = tokio::time::timeout(ANSWER, self.proxy.read_response()).await;
                return Err(error.context("the app didn't finish"));
            }
        };
        if !stopped.starts_with('T') {
            bail!("the app ended meanwhile: {}", readable(&stopped));
        }
        let pc = self.register(registers.pc, thread).await?;
        if pc != RETURN {
            let why: String = stopped.chars().take(200).collect();
            bail!("the app crashed meanwhile, its main thread at {pc:#x}: {why}");
        }
        self.register(registers.arguments[0], thread).await
    }

    async fn registers(&mut self) -> Result<Registers> {
        let mut names = Vec::new();
        // x0 to x28, fp, lr, sp and pc come first; then the vector registers.
        while names.len() < 64 {
            let info = self
                .ask(&format!("qRegisterInfo{:x}", names.len()), ANSWER)
                .await?;
            if info.is_empty() || is_error(&info) {
                break;
            }
            let name = info.split(';').find_map(|f| f.strip_prefix("name:"));
            names.push(name.unwrap_or_default().to_owned());
        }
        let find = |name: &str| {
            names
                .iter()
                .position(|n| n == name)
                .map(|i| i as u32)
                .with_context(|| format!("the debugger has no register {name}"))
        };
        Ok(Registers {
            arguments: [find("x0")?, find("x1")?, find("x2")?, find("x3")?],
            lr: find("lr")?,
            sp: find("sp")?,
            pc: find("pc")?,
        })
    }

    async fn register(&mut self, register: u32, thread: &str) -> Result<u64> {
        let value = self.get(&format!("p{register:x};thread:{thread};")).await?;
        let bytes = unhex(&value)?;
        Ok(u64::from_le_bytes(bytes[..].try_into()?))
    }

    async fn memory(&mut self, address: u64, size: u64) -> Result<Vec<u8>> {
        let bytes = unhex(&self.get(&format!("m{address:x},{size:x}")).await?)?;
        if bytes.len() as u64 != size {
            bail!("{size} bytes at {address:#x} can't be read");
        }
        Ok(bytes)
    }

    /// The address of the function `symbol` of the loaded library whose path ends in `library`.
    async fn function(&mut self, library: &str, symbol: &str) -> Result<u64> {
        // '}' is escaped in both directions.
        let images = self
            .get("jGetLoadedDynamicLibrariesInfos:{\"fetch_all_solibs\":true}]")
            .await?;
        let images: serde_json::Value =
            serde_json::from_str(&unescape(&images)).context("reading the libraries of the app")?;
        let base = images["images"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|i| i["pathname"].as_str().is_some_and(|p| p.ends_with(library)))
            .and_then(|i| i["load_address"].as_u64())
            .with_context(|| format!("the app hasn't loaded {library}"))?;

        let header = self.memory(base, 32).await?;
        let size = u32::from_le_bytes(header[20..24].try_into()?).into();
        if size > TABLE_LIMIT {
            bail!("{library} has {size} bytes of load commands");
        }
        let commands = self.memory(base + 32, size).await?;
        let (offset, size) = exports(&commands)
            .filter(|(_, size)| *size <= TABLE_LIMIT)
            .with_context(|| format!("{library} has no table of exports"))?;
        let trie = self.memory(base.wrapping_add(offset), size).await?;
        let function = exported(&trie, symbol)
            .with_context(|| format!("{library} doesn't export {symbol}"))?;
        Ok(base.wrapping_add(function))
    }
}

/// `Exx`, or `Exx;` and a text in hexadecimal.
fn is_error(answer: &str) -> bool {
    let code = answer.strip_prefix('E').and_then(|a| a.get(..2));
    code.is_some_and(|c| u8::from_str_radix(c, 16).is_ok())
        && matches!(answer.as_bytes().get(3), None | Some(b';'))
}

pub(crate) fn readable(answer: &str) -> String {
    if answer.is_empty() {
        return "it doesn't know this request".into();
    }
    let text = answer.split_once(';').and_then(|(_, t)| unhex(t).ok());
    match text {
        Some(text) if is_error(answer) => {
            format!("{} ({})", String::from_utf8_lossy(&text), &answer[..3])
        }
        _ => answer.to_owned(),
    }
}

fn number(hex: &str) -> Result<u64> {
    u64::from_str_radix(hex, 16).with_context(|| format!("{hex} is not an address"))
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        bail!("not hexadecimal: {text}");
    }
    (0..text.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&text[i..i + 2], 16)
                .with_context(|| format!("not hexadecimal: {text}"))
        })
        .collect()
}

/// `}` followed by a character xor 0x20 stands for that character.
fn unescape(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '}' => plain.extend(chars.next().map(|c| (c as u8 ^ 0x20) as char)),
            c => plain.push(c),
        }
    }
    plain
}

/// Where the export trie of a loaded library is, from its header, and its size, given its
/// load commands.
fn exports(commands: &[u8]) -> Option<(u64, u64)> {
    const SEGMENT_64: u32 = 0x19;
    const DYLD_INFO: u32 = 0x22;
    const DYLD_INFO_ONLY: u32 = 0x8000_0022;
    const DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
    let word = |at: usize| {
        Some(u32::from_le_bytes(
            commands.get(at..at + 4)?.try_into().ok()?,
        ))
    };
    let long = |at: usize| {
        Some(u64::from_le_bytes(
            commands.get(at..at + 8)?.try_into().ok()?,
        ))
    };

    let (mut text, mut linkedit, mut trie) = (None, None, None);
    let mut at = 0;
    while at < commands.len() {
        let size = word(at + 4)? as usize;
        match word(at)? {
            SEGMENT_64 => {
                let name = commands.get(at + 8..at + 24)?;
                if name.starts_with(b"__TEXT\0") {
                    text = Some(long(at + 24)?);
                } else if name.starts_with(b"__LINKEDIT\0") {
                    linkedit = Some((long(at + 24)?, long(at + 40)?));
                }
            }
            DYLD_INFO | DYLD_INFO_ONLY => trie = Some((word(at + 40)?, word(at + 44)?)),
            DYLD_EXPORTS_TRIE => trie = Some((word(at + 8)?, word(at + 12)?)),
            _ => {}
        }
        at += size.max(8);
    }
    let (address, file_offset) = linkedit?;
    let (offset, size) = trie?;
    let offset = address
        .wrapping_sub(text?)
        .wrapping_add(u64::from(offset))
        .wrapping_sub(file_offset);
    Some((offset, size.into()))
}

/// The offset from the header of the function `symbol`, in an export trie.
fn exported(trie: &[u8], symbol: &str) -> Option<u64> {
    const REEXPORT: u64 = 0x08;
    fn uleb(trie: &[u8], at: &mut usize) -> Option<u64> {
        let (mut value, mut shift) = (0u64, 0);
        loop {
            let byte = *trie.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f).checked_shl(shift)?;
            shift += 7;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
    }
    let mut left = symbol.as_bytes();
    let mut at = 0;
    'node: loop {
        let terminal = uleb(trie, &mut at)? as usize;
        if left.is_empty() {
            if terminal == 0 || uleb(trie, &mut at)? & REEXPORT != 0 {
                return None;
            }
            return uleb(trie, &mut at);
        }
        at = at.checked_add(terminal)?;
        let children = *trie.get(at)?;
        at += 1;
        for _ in 0..children {
            let edge = trie.get(at..)?.split(|b| *b == 0).next()?;
            at += edge.len() + 1;
            let node = uleb(trie, &mut at)? as usize;
            if !edge.is_empty()
                && let Some(rest) = left.strip_prefix(edge)
            {
                (left, at) = (rest, node);
                continue 'node;
            }
        }
        return None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::*;

    const BASE: u64 = 0x1_9000_0000;
    const KERNEL: u64 = 0x1_9100_0000;
    const MEMORY: u64 = 0x1_0500_0000;
    const ERRNO: u64 = 0x1_0600_0000;
    const FROM: &str = "/private/var/containers/Bundle/Application/A/Hello.app";
    const TO: &str = "/private/var/mobile/Containers/Data/Application/B/tmp/compote-fetch";

    /// The trie ld64.lld wrote for a library that exports `_copyfile` at 0x4000,
    /// `_copyfile_state_alloc` at 0x4018 and `___error` at 0x4020, as llvm-objdump
    /// --exports-trie reads it.
    fn trie() -> Vec<u8> {
        b"\x00\x01_\x00\x05\x00\x03copyfile\x00\x21other\x00;__error\x00A\x04\x00\x80\x80\x01\x01_state_alloc\x005\x04\x00\x98\x80\x01\x00\x04\x00\xa8\x80\x01\x00\x04\x00\xa0\x80\x01\x00\x00"
            .to_vec()
    }

    /// A trie with `___error` at 0x4020 and `_mach_msg2_trap` at 0x4030.
    fn kernel_trie() -> Vec<u8> {
        b"\x00\x02___error\x00\x1d_mach_msg2_trap\x00\x23\x04\x00\xa0\x80\x01\x00\x04\x00\xb0\x80\x01\x00"
            .to_vec()
    }

    /// The header and load commands of a library, its trie 0x4000 after its header.
    fn library(trie: Vec<u8>) -> Vec<u8> {
        let segment = |name: &[u8], address: u64, offset: u64| {
            let mut command = [0x19u32.to_le_bytes(), 72u32.to_le_bytes()].concat();
            command.extend(name);
            command.resize(24, 0);
            for value in [address, 0x1000, offset, 0x1000] {
                command.extend(value.to_le_bytes());
            }
            command.resize(72, 0);
            command
        };
        let mut commands = segment(b"__TEXT", 0x1_8000_0000, 0);
        // As in the shared cache: far from the text in memory, at an offset of its own.
        commands.extend(segment(b"__LINKEDIT", 0x1_8000_3000, 0x7000));
        for value in [0x8000_0033, 16, 0x8000, trie.len() as u32] {
            commands.extend(value.to_le_bytes());
        }
        let mut image = vec![0; 32];
        image[20..24].copy_from_slice(&(commands.len() as u32).to_le_bytes());
        image.extend(commands);
        image.resize(0x4000, 0);
        image.extend(trie);
        image
    }

    #[test]
    fn finds_exported_functions() {
        let image = library(trie());
        let (offset, size) = exports(&image[32..32 + 72 * 2 + 16]).unwrap();
        assert_eq!((offset, size), (0x4000, trie().len() as u64));
        for (symbol, address) in [
            ("_copyfile", Some(0x4000)),
            ("_copyfile_state_alloc", Some(0x4018)),
            ("___error", Some(0x4020)),
            ("_copy", None),
            ("_copyfile_", None),
            ("_other", Some(0x4028)),
            ("_missing", None),
        ] {
            assert_eq!(exported(&trie(), symbol), address, "{symbol}");
        }
        for (symbol, address) in [("___error", 0x4020), ("_mach_msg2_trap", 0x4030)] {
            assert_eq!(exported(&kernel_trie(), symbol), Some(address), "{symbol}");
        }
        // Cut anywhere, it is no answer rather than a panic.
        for end in 0..trie().len() {
            exported(&trie()[..end], "_copyfile_state_alloc");
        }
    }

    #[test]
    fn errors_are_told_from_answers() {
        assert!(is_error("E08"));
        assert!(is_error("E96;6e6f"));
        assert!(!is_error("E0123456"));
        assert!(!is_error("OK"));
        assert_eq!(readable("E96;6e6f"), "no (E96)");
        assert_eq!(unescape("{\"a\":{}]}]"), "{\"a\":{}}");
    }

    /// How a called function ends.
    #[derive(Clone, Copy)]
    enum End {
        Returns(u64),
        Crashes,
        Exits,
        Never,
    }
    use End::*;

    /// What was asked of the app.
    #[derive(Debug, Default)]
    struct Seen {
        /// The function, its arguments and the stack.
        calls: Vec<(u64, Vec<u64>, u64)>,
        interrupted: bool,
        killed: bool,
        detached: bool,
    }

    /// A debugserver with one app, its main thread at `pc`, whose functions end as `ends`
    /// says, one per call.
    async fn debugserver(mut stream: DuplexStream, pc: u64, mut ends: Vec<End>, seen: Shared) {
        let mut registers = [0u64; 33];
        registers[32] = pc;
        registers[31] = 0x1_6fff_f008;
        let mut memory = Vec::new();
        let mut acks = true;
        loop {
            let mut packet = Vec::new();
            loop {
                let Ok(byte) = stream.read_u8().await else {
                    return;
                };
                match byte {
                    b'#' => break,
                    b'$' => packet.clear(),
                    3 => {
                        seen.lock().unwrap().interrupted = true;
                        stream.write_all(b"$T11thread:a1;#00").await.unwrap();
                    }
                    byte => packet.push(byte),
                }
            }
            stream.read_exact(&mut [0; 2]).await.unwrap();
            let packet = String::from_utf8(packet).unwrap();
            let hex_number = |t: &str| u64::from_str_radix(t, 16).unwrap();
            let of_thread = |t: &str| t.strip_suffix(";thread:a1;").unwrap().to_owned();
            let answer = if let Some(index) = packet.strip_prefix("qRegisterInfo") {
                match hex_number(index) {
                    i @ 0..=28 => format!("name:x{i};bitsize:64;"),
                    i @ 29..=32 => format!("name:{};", ["fp", "lr", "sp", "pc"][i as usize - 29]),
                    _ => "E45".into(),
                }
            } else if packet.starts_with("jGet") {
                assert!(packet.ends_with("true}]"));
                let image = |(name, base): (&str, u64)| {
                    format!("{{\"load_address\":{base},\"pathname\":\"/usr/lib/system/{name}\"}}]")
                };
                let images = [
                    ("libcopyfile.dylib", BASE),
                    ("libsystem_kernel.dylib", KERNEL),
                ];
                format!("{{\"images\":[{}]}}]", images.map(image).join(","))
            } else if let Some(size) = packet.strip_prefix("_M") {
                assert_eq!(size, format!("{:x},rw", FROM.len() + TO.len() + 2));
                format!("{MEMORY:x}")
            } else if let Some(write) = packet.strip_prefix('M') {
                let (_, data) = write.split_once(':').unwrap();
                memory = unhex(data).unwrap();
                "OK".into()
            } else if let Some(read) = packet.strip_prefix('m') {
                let (address, size) = read.split_once(',').unwrap();
                let size = hex_number(size) as usize;
                match hex_number(address) {
                    ERRNO => "01000000".into(),
                    address => {
                        let (base, image) = if address < KERNEL {
                            (BASE, library(trie()))
                        } else {
                            (KERNEL, library(kernel_trie()))
                        };
                        let at = (address - base) as usize;
                        crate::afc::hex(&image[at..at + size])
                    }
                }
            } else if let Some(write) = packet.strip_prefix('P') {
                let write = of_thread(write);
                let (register, value) = write.split_once('=').unwrap();
                let value = unhex(value).unwrap();
                registers[hex_number(register) as usize] =
                    u64::from_le_bytes(value.try_into().unwrap());
                "OK".into()
            } else if let Some(register) = packet.strip_prefix('p') {
                let value = registers[hex_number(&of_thread(register)) as usize];
                crate::afc::hex(&value.to_le_bytes())
            } else {
                match packet.as_str() {
                    "QStartNoAckMode" | "QThreadSuffixSupported" | "QEnableErrorStrings" => {
                        "OK".into()
                    }
                    "vAttach;1f4" => "T11thread:a1;".into(),
                    "vAttach;1f5" => format!("E96;{}", crate::afc::hex(b"not allowed")),
                    "qfThreadInfo" => "ma1,a2".into(),
                    "QSaveRegisterState;thread:a1;" => "1".into(),
                    "c" => {
                        let call = (registers[32], registers[..4].to_vec(), registers[31]);
                        seen.lock().unwrap().calls.push(call);
                        // The app prints something meanwhile.
                        stream.write_all(b"$O6869#00").await.unwrap();
                        match ends.remove(0) {
                            Returns(result) => {
                                registers[0] = result;
                                registers[32] = registers[30];
                                "T0bthread:a1;metype:1;".into()
                            }
                            Crashes => "T05thread:a2;metype:6;".into(),
                            Exits => "W01".into(),
                            Never => continue,
                        }
                    }
                    "D" => {
                        seen.lock().unwrap().detached = true;
                        "OK".into()
                    }
                    "k" => {
                        seen.lock().unwrap().killed = true;
                        "X09".into()
                    }
                    other => panic!("unexpected packet {other}"),
                }
            };
            let ack = if acks { "+" } else { "" };
            let answer = format!("{ack}${answer}#00");
            stream.write_all(answer.as_bytes()).await.unwrap();
            if packet == "QStartNoAckMode" {
                acks = false;
            }
            if packet.starts_with('M') {
                let paths = [FROM.as_bytes(), b"\0", TO.as_bytes(), b"\0"].concat();
                assert_eq!(memory, paths);
            }
        }
    }

    type Shared = Arc<Mutex<Seen>>;

    /// In mach_msg2_trap, after its svc instruction.
    const WAITING: u64 = KERNEL + 0x4038;

    /// Copies the bundle of the app `pid`, its main thread at `pc`. Gives the error as text.
    async fn copy(pid: u32, pc: u64, force: bool, ends: &[End]) -> (Result<bool, String>, Seen) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let seen = Shared::default();
        tokio::spawn(debugserver(theirs, pc, ends.to_vec(), seen.clone()));
        let mut debugger = Debugger {
            proxy: DebugProxyClient::new(ours),
            copying: Duration::from_millis(200),
        };
        let copied = debugger.copy(pid, FROM, TO, force).await;
        let seen = std::mem::take(&mut *seen.lock().unwrap());
        (copied.map_err(|e| format!("{e:#}")), seen)
    }

    #[tokio::test]
    async fn the_app_is_made_to_copy_its_bundle() {
        let (copied, seen) = copy(500, WAITING, false, &[Returns(0)]).await;
        assert_eq!(copied, Ok(true));
        let to = MEMORY + FROM.len() as u64 + 1;
        let call = (BASE + 0x4000, vec![MEMORY, to, 0, 0x8008], 0x1_6fff_ec00);
        assert_eq!(seen.calls, [call]);
        assert!(seen.killed && !seen.detached);
    }

    #[tokio::test]
    async fn an_app_still_starting_is_left_alone_until_forced() {
        for busy in [BASE + 0x5000, KERNEL + 0x4030 + 12] {
            let (copied, seen) = copy(500, busy, false, &[]).await;
            assert_eq!(copied, Ok(false));
            assert!(seen.detached && !seen.killed && seen.calls.is_empty());
        }
        let (copied, seen) = copy(500, BASE + 0x5000, true, &[Returns(0)]).await;
        assert_eq!((copied, seen.calls.len()), (Ok(true), 1));
    }

    #[tokio::test]
    async fn a_refused_copy_gives_the_errno() {
        let ends = [Returns(0xffff_ffff), Returns(ERRNO)];
        let (copied, seen) = copy(500, WAITING, false, &ends).await;
        let error = copied.unwrap_err();
        assert!(error.contains("errno 1 "), "{error}");
        assert_eq!(seen.calls[1].0, KERNEL + 0x4020);
        assert!(seen.killed);
    }

    #[tokio::test]
    async fn an_app_that_crashes_ends_or_hangs_is_said_so_and_closed() {
        for (end, why) in [
            (Crashes, "crashed meanwhile"),
            (Exits, "ended meanwhile: W01"),
            (Never, "didn't finish"),
        ] {
            let (copied, seen) = copy(500, WAITING, false, &[end]).await;
            let error = copied.unwrap_err();
            assert!(error.contains(why), "{error}");
            assert!(seen.killed, "{why}");
            assert_eq!(seen.interrupted, matches!(end, Never));
        }
    }

    #[tokio::test]
    async fn an_app_that_cant_be_debugged_is_said_so() {
        let (copied, _) = copy(501, WAITING, false, &[]).await;
        let error = copied.unwrap_err();
        assert!(error.contains("not allowed"), "{error}");
    }
}
