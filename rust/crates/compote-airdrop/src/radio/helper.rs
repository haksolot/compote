//! The helper: the one program with rights over the network, `compote-awdl`.
//!
//! It takes the card, carries AWDL's frames between the air and its caller, and gives the card
//! back when the caller closes its end or dies, when it is asked to end, when anything fails,
//! and after half an hour. What it left when it was killed, its next start undoes first.
//!
//! Its caller is not trusted, nor is the air. It takes no name, no path and no command: only
//! `run` or `restore`, and `--simulated`, which has it take the kernel's simulated card and no
//! other. It sends only frames of AWDL, from the address it chose, and gives only frames of
//! AWDL.

use std::{
    ffi::OsString,
    io::{self, Write},
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::{RecvFlags, SendFlags, SocketType, recv, send, sockopt::socket_type},
    thread::CapabilitySet,
};

use super::{
    Message,
    borrow::{Back, Ops, System, Taken, give_back, take},
    cards::{Hardware, TESTED, candidates, choose},
    clock, radiotap,
    record::{DIRECTORY, Held},
    sys,
};
use crate::awdl::{MacAddr, frame};

/// How long the card is taken for at the most.
const LIMIT: Duration = Duration::from_secs(30 * 60);
const MAX_FRAME: usize = 16 << 10;
/// Read from one side before the other has its turn.
const BURST: usize = 64;

pub fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(|a| a.to_str()).collect();
    let done = match arguments[..] {
        [Some("run")] => run(false),
        [Some("run"), Some("--simulated")] => run(true),
        [Some("restore")] => restore(),
        _ => Err("compote runs this program itself, to take the Wi-Fi card for AirDrop".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// What both need: its rights and no other, nothing that stops it half way, and the record.
fn start() -> Result<(OwnedFd, Held, System), String> {
    let rights = CapabilitySet::NET_ADMIN | CapabilitySet::NET_RAW;
    sys::keep_only(rights).map_err(|_| {
        "the AirDrop helper does not have its rights: run compote setup --airdrop".to_owned()
    })?;
    let signals = sys::end_signals().map_err(|e| format!("signals: {e}"))?;
    let held = Held::open(Path::new(DIRECTORY))?;
    let system = System::open().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => "this computer has no Wi-Fi card".to_owned(),
        _ => format!("asking the kernel for its Wi-Fi cards: {error}"),
    })?;
    Ok((signals, held, system))
}

fn restore() -> Result<(), String> {
    let (_signals, held, mut system) = start()?;
    if let Some(back) = give_back(&mut system, &held)? {
        let said = io::stdout().write_all(&Message::Back(back).write());
        said.map_err(|e| format!("saying how the Wi-Fi is: {e}"))?;
    }
    Ok(())
}

fn run(simulated: bool) -> Result<(), String> {
    let stdin = io::stdin();
    let caller = stdin.as_fd();
    if !matches!(socket_type(caller), Ok(SocketType::SEQPACKET)) {
        return Err("compote runs this program itself".into());
    }
    let say = |message: Message| {
        // A caller that is gone is noticed when it is next read.
        let _ = send(caller, &message.write(), SendFlags::NOSIGNAL);
    };
    let done = serve(caller, simulated, &say);
    if let Err(error) = &done {
        say(Message::Failed(error.clone()));
    }
    // It was said to the caller.
    Ok(())
}

fn serve(caller: BorrowedFd, simulated: bool, say: &dyn Fn(Message)) -> Result<(), String> {
    let (signals, held, mut system) = start()?;
    give_back(&mut system, &held)?;
    let asking = |error: io::Error| format!("asking the kernel for its Wi-Fi cards: {error}");
    let interfaces = system.interfaces().map_err(asking)?;
    let found = candidates(&interfaces, Hardware::of, |wiphy| {
        system.abilities(wiphy).unwrap_or_default()
    });
    let card = choose(found, TESTED, simulated)?;
    let taken = take(&mut system, &held, &card)?;
    let ended = carry(caller, &signals, taken, say);
    let back = give_back(&mut system, &held)?;
    ended.map_err(|error| format!("the Wi-Fi card stopped: {error}"))?;
    say(Message::Back(back.unwrap_or(Back::WasNotConnected)));
    Ok(())
}

/// Carries frames until it is time to end.
fn carry(
    caller: BorrowedFd,
    signals: &OwnedFd,
    taken: Taken,
    say: &dyn Fn(Message),
) -> io::Result<()> {
    let air = sys::packet_socket(taken.monitor)?;
    // The last thing that this right was for.
    sys::keep_only(CapabilitySet::NET_ADMIN)?;
    say(Message::Ready(taken.address));
    let end = Instant::now() + LIMIT;
    let mut buffer = vec![0; MAX_FRAME];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        let timeout = Timespec {
            tv_sec: left.as_secs() as i64 + 1,
            tv_nsec: 0,
        };
        let mut fds = [
            PollFd::new(signals, PollFlags::IN),
            PollFd::from_borrowed_fd(caller, PollFlags::IN),
            PollFd::new(&air, PollFlags::IN),
        ];
        match poll(&mut fds, Some(&timeout)) {
            Err(rustix::io::Errno::INTR) => continue,
            result => result?,
        };
        let [signal, from_caller, from_air] = fds.map(|fd| !fd.revents().is_empty());
        if signal {
            return Ok(());
        }
        if from_air {
            for _ in 0..BURST {
                let Some(length) = next(air.as_fd(), &mut buffer)? else {
                    break;
                };
                let heard = clock();
                if let Some(frame) = heard_frame(&buffer[..length], taken.address) {
                    let message = Message::Frame(heard, frame.to_vec()).write();
                    let flags = SendFlags::NOSIGNAL | SendFlags::DONTWAIT;
                    // Lost when the caller is slow to read, as it could be on the air.
                    let _ = send(caller, &message, flags);
                }
            }
        }
        if from_caller {
            for _ in 0..BURST {
                let Some(length) = next(caller, &mut buffer)? else {
                    break;
                };
                if length == 0 {
                    return Ok(());
                }
                if may_send(&buffer[..length], taken.address) {
                    let frame = [&radiotap::SEND, &buffer[..length]].concat();
                    match send(&air, &frame, SendFlags::DONTWAIT) {
                        // The card has too many already: it is lost.
                        Err(rustix::io::Errno::AGAIN | rustix::io::Errno::NOBUFS) => {}
                        result => drop(result?),
                    }
                }
            }
        }
    }
}

/// The length of the next datagram, `None` when none waits. One that is longer than the buffer
/// is cut, and then malformed.
fn next(fd: BorrowedFd, buffer: &mut [u8]) -> io::Result<Option<usize>> {
    match recv(fd, buffer, RecvFlags::DONTWAIT) {
        Ok((_, length)) => Ok(Some(length)),
        Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Ok(None),
        // The caller died.
        Err(rustix::io::Errno::CONNRESET) => Ok(Some(0)),
        Err(error) => Err(error.into()),
    }
}

/// What the caller may send: a frame of AWDL, in the name of the address it was given.
pub fn may_send(bytes: &[u8], own: MacAddr) -> bool {
    matches!(frame::read(bytes), Ok(Some(frame)) if frame.from() == own)
}

/// What the caller is given of the air: the frames of AWDL that others sent.
pub fn heard_frame(bytes: &[u8], own: MacAddr) -> Option<&[u8]> {
    let bytes = radiotap::read(bytes)?;
    match frame::read(bytes) {
        Ok(Some(frame)) if frame.from() != own => Some(bytes),
        _ => None,
    }
}
