//! The computer's own Wi-Fi card as a [`Radio`], on Linux, through the kernel's driver.
//!
//! [`Card::take`] runs the helper (`compote-awdl`), the only part with rights over the network
//! and the only one that changes anything: it takes the Wi-Fi down, makes an ad-hoc cell and a
//! monitor interface in its place on channel 6, carries the frames, and gives the card back.
//! Its caller needs no right.
//!
//! - It takes only a card of [`cards::TESTED`], and none is there yet.
//! - Whoever dies, the Wi-Fi comes back: the kernel removes the interfaces with the helper, the
//!   helper outlives its caller, the caller undoes what a killed helper left, and when both were
//!   killed the next [`Card::take`] or [`restore`] does.
//! - A frozen kernel is beyond this: a user of owly reports a panic about one start in four on
//!   an Intel AX201 (<https://github.com/t4t5/owly/issues/123>).
//!
//! How it is done was learned from owly (MIT, <https://github.com/t4t5/owly>), whose code is not
//! here.

mod borrow;
pub mod cards;
pub mod helper;
mod manager;
mod netlink;
mod nl80211;
mod radiotap;
mod record;
mod sys;
#[cfg(test)]
mod tests;

use std::{
    io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use rustix::{
    net::{
        AddressFamily, RecvFlags, SendFlags, Shutdown, SocketFlags, SocketType, recv, send,
        shutdown, socketpair,
    },
    time::{ClockId, clock_gettime},
};

use crate::awdl::{MacAddr, Radio};
use borrow::{Ops, System};
use cards::{Hardware, TESTED, candidates, choose};

pub use borrow::Back;
pub use nl80211::CHANNEL;

/// Where `compote setup --airdrop` puts the helper: only root can change it there.
pub const HELPER: &str = "/usr/local/libexec/compote-awdl";

/// The microseconds of the clock that [`Card`] says when a frame was heard in.
pub fn clock() -> u64 {
    let now = clock_gettime(ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
}

/// What root runs to install the helper, which it reads from its input, for this user alone.
/// Nothing is run from a place that the user can write.
pub fn install_script(user: u32, group: u32) -> String {
    let state = record::DIRECTORY;
    format!(
        "set -e; umask 022; mkdir -p \"$(dirname {HELPER})\"; cat > {HELPER}.new; \
         chown 0:{group} {HELPER}.new; chmod 0750 {HELPER}.new; \
         setcap cap_net_admin,cap_net_raw+ep {HELPER}.new; mv -f {HELPER}.new {HELPER}; \
         mkdir -p {state}; chmod 0700 {state}; chown {user} {state}"
    )
}

/// Which card AirDrop would take, or why none, asked without any right or change.
pub fn check() -> Result<String, String> {
    let found = System::open().and_then(|mut system| {
        let interfaces = system.interfaces()?;
        Ok(candidates(&interfaces, Hardware::of, |wiphy| {
            system.abilities(wiphy).unwrap_or_default()
        }))
    });
    // Without a card, the kernel may not have loaded its Wi-Fi at all.
    let card = choose(found.unwrap_or_default(), TESTED, false)?;
    Ok(card.station.name)
}

/// What the helper says, a datagram each. It hears frames only, as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Message {
    /// The card is taken, with this address.
    Ready(MacAddr),
    /// Heard at this time.
    Frame(u64, Vec<u8>),
    /// It ended, and the card is back unless this says otherwise.
    Failed(String),
    /// It ended as it was asked to.
    Back(Back),
}

impl Message {
    fn write(&self) -> Vec<u8> {
        match self {
            Message::Ready(address) => [b"R", &address.0[..]].concat(),
            Message::Frame(at, frame) => [b"F", &at.to_le_bytes()[..], frame].concat(),
            Message::Failed(error) => [b"E", error.as_bytes()].concat(),
            Message::Back(Back::Connected) => b"B1".into(),
            Message::Back(Back::NotConnected) => b"B0".into(),
            Message::Back(Back::WasNotConnected) => b"B-".into(),
        }
    }

    fn read(bytes: &[u8]) -> Option<Message> {
        let (kind, rest) = bytes.split_first()?;
        Some(match (kind, rest) {
            (b'R', _) => Message::Ready(MacAddr(rest.try_into().ok()?)),
            (b'F', _) => {
                let (at, frame) = rest.split_first_chunk()?;
                Message::Frame(u64::from_le_bytes(*at), frame.to_vec())
            }
            (b'E', _) => Message::Failed(String::from_utf8_lossy(rest).into_owned()),
            (b'B', b"1") => Message::Back(Back::Connected),
            (b'B', b"0") => Message::Back(Back::NotConnected),
            (b'B', b"-") => Message::Back(Back::WasNotConnected),
            _ => return None,
        })
    }
}

/// The computer's Wi-Fi card, taken from the Wi-Fi for as long as this value lives and at most
/// half an hour.
///
/// Give it back with [`Card::give_back`], which waits for the Wi-Fi. Dropped, or when the program
/// dies, it is given back as well, with nobody to say how it went.
pub struct Card {
    helper: PathBuf,
    child: Child,
    socket: OwnedFd,
    address: MacAddr,
    /// How it was given back, or why it was not.
    ended: Option<Result<Back, String>>,
}

impl Card {
    /// Takes the card. The user's Wi-Fi stops: call it only when the user asked for AirDrop, and
    /// was told. The error is for the user.
    pub fn take() -> Result<Card, String> {
        if !Path::new(HELPER).exists() {
            return Err("AirDrop is not set up: run compote setup --airdrop".into());
        }
        Card::from_helper(Path::new(HELPER), &["run"])
    }

    /// Takes the kernel's simulated card, for tests.
    pub fn take_simulated() -> Result<Card, String> {
        Card::from_helper(Path::new(HELPER), &["run", "--simulated"])
    }

    fn from_helper(helper: &Path, arguments: &[&str]) -> Result<Card, String> {
        let failed = |error: io::Error| format!("{}: {error}", helper.display());
        let kind = SocketType::SEQPACKET;
        let pair = socketpair(AddressFamily::UNIX, kind, SocketFlags::CLOEXEC, None);
        let (socket, theirs) = pair.map_err(|e| failed(e.into()))?;
        let child = Command::new(helper)
            .args(arguments)
            .stdin(Stdio::from(theirs))
            .stdout(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let mut card = Card {
            helper: helper.into(),
            child,
            socket,
            address: MacAddr([0; 6]),
            ended: None,
        };
        match card.next(RecvFlags::empty()) {
            Ok(Some(Message::Ready(address))) => {
                card.address = address;
                Ok(card)
            }
            Ok(Some(Message::Failed(error))) => {
                card.ended = Some(Err(error.clone()));
                let _ = card.child.wait();
                Err(error)
            }
            _ => Err("the AirDrop helper ended before it had the card".into()),
        }
    }

    /// The address to give the link: the card acknowledges what is sent to it, and nothing goes
    /// out in the name of another.
    pub fn address(&self) -> MacAddr {
        self.address
    }

    /// The process of the helper.
    pub fn helper(&self) -> u32 {
        self.child.id()
    }

    /// Gives the card back, and waits until the Wi-Fi is connected again, for a minute at most.
    /// The error is for the user.
    pub fn give_back(mut self) -> Result<Back, String> {
        let _ = shutdown(&self.socket, Shutdown::Write);
        while self.ended.is_none() {
            match self.next(RecvFlags::empty()) {
                Ok(Some(message)) => self.note(&message),
                Ok(None) | Err(_) => break,
            }
        }
        let _ = self.child.wait();
        let ended = self.ended.take().unwrap_or_else(|| {
            // The helper was killed.
            let back = restore_with(&self.helper)?;
            Ok(back.unwrap_or(Back::WasNotConnected))
        });
        self.ended = Some(ended.clone());
        ended
    }

    fn note(&mut self, message: &Message) {
        match message {
            Message::Back(back) => self.ended = Some(Ok(*back)),
            Message::Failed(error) => self.ended = Some(Err(error.clone())),
            Message::Ready(_) | Message::Frame(..) => {}
        }
    }

    /// The next message. `None` when there is none yet, which only a call that does not wait
    /// says; the error is that there will be no other.
    fn next(&self, flags: RecvFlags) -> io::Result<Option<Message>> {
        let mut buffer = vec![0; 32 << 10];
        loop {
            match recv(&self.socket, &mut buffer[..], flags) {
                Ok((_, 0)) => return Err(io::ErrorKind::ConnectionAborted.into()),
                Ok((_, length)) => {
                    let message = Message::read(&buffer[..length]);
                    return message.map(Some).ok_or(io::ErrorKind::InvalidData.into());
                }
                // It ended with frames of ours unread, which is said once and before its last words.
                Err(rustix::io::Errno::INTR | rustix::io::Errno::CONNRESET) => {}
                Err(rustix::io::Errno::AGAIN) => return Ok(None),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

/// Undoes what a compote that was killed left of its use of the card. `None` when it left
/// nothing.
pub fn restore() -> Result<Option<Back>, String> {
    restore_with(Path::new(HELPER))
}

fn restore_with(helper: &Path) -> Result<Option<Back>, String> {
    let output = Command::new(helper)
        .arg("restore")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", helper.display()))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let killed = "the AirDrop helper was killed".to_owned();
        return Err(if said.is_empty() { killed } else { said });
    }
    Ok(match Message::read(&output.stdout) {
        Some(Message::Back(back)) => Some(back),
        _ => None,
    })
}

impl Drop for Card {
    fn drop(&mut self) {
        if self.ended.is_some() {
            return;
        }
        // It ends when the socket closes, unless it was killed before.
        let killed = |child: &mut Child| {
            let status = child.try_wait().ok().flatten();
            status.is_some_and(|s| s.signal().is_some())
        };
        if killed(&mut self.child) {
            let _ = restore_with(&self.helper);
        }
    }
}

/// Readable when a frame waits.
impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

impl Radio for Card {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        let flags = SendFlags::NOSIGNAL | SendFlags::DONTWAIT;
        match send(&self.socket, frame, flags) {
            // The helper has too many already: it is lost, as it could be on the air.
            Err(rustix::io::Errno::AGAIN) => Ok(()),
            result => Ok(result.map(drop)?),
        }
    }

    fn receive(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        let Some(message) = self.next(RecvFlags::DONTWAIT)? else {
            return Ok(None);
        };
        self.note(&message);
        match message {
            Message::Frame(at, frame) => Ok(Some((at, frame))),
            Message::Failed(error) => Err(io::Error::other(error)),
            _ => Err(io::ErrorKind::ConnectionAborted.into()),
        }
    }
}
