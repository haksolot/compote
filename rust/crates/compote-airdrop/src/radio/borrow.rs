//! Takes the card, and gives it back: the steps of both, over what does them ([`System`]).
//!
//! The Wi-Fi is taken down before anything else has a channel, and the channel is given once,
//! by the cell. So the card never changes band while it is connected, which locked one up
//! (<https://github.com/t4t5/owly/issues/175>).

use std::{io, thread::sleep, time::Duration};

use uuid::Uuid;

use super::{
    cards::Candidate,
    manager::{self, Managed},
    netlink::{Attrs, Socket},
    nl80211::{Abilities, CHANNEL_MHZ, Interface, Kind, Nl80211},
    record::{self, Held, Record},
};
use crate::awdl::MacAddr;

/// The ad-hoc cell, whose address the card acknowledges frames for.
pub const CELL: &str = "compote-cell";
/// Hears and sends the frames.
pub const MONITOR: &str = "compote-mon";

const TICK: Duration = Duration::from_millis(50);
/// To wait for a cell to start, and for interfaces to go: 10 s.
const SOON: u32 = 200;
/// NetworkManager says that it let go before wpa_supplicant has, which makes a station of the cell
/// some 10 ms later: 1 s.
const SETTLE: u32 = 20;
/// To start the cell.
const TRIES: u32 = 10;
/// For the Wi-Fi to connect by itself, and again once asked to: 20 s each.
const CONNECT: u32 = 400;

/// An interface as a network interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub up: bool,
    /// Traffic can go: for a station, it is connected.
    pub running: bool,
}

/// What the steps are made of.
pub trait Ops {
    fn interfaces(&mut self) -> io::Result<Vec<Interface>>;
    fn abilities(&mut self, wiphy: u32) -> io::Result<Abilities>;
    fn state(&mut self, index: u32) -> io::Result<State>;
    fn set_up(&mut self, index: u32, up: bool) -> io::Result<()>;
    /// Keeps the kernel from speaking IPv6 of its own on the interface.
    fn silence(&mut self, index: u32) -> io::Result<()>;
    fn add(&mut self, wiphy: u32, name: &str, kind: Kind, address: MacAddr) -> io::Result<u32>;
    /// Makes a cell of this address of an interface that is down.
    fn make_cell(&mut self, index: u32, address: MacAddr) -> io::Result<()>;
    fn delete(&mut self, index: u32) -> io::Result<()>;
    fn join_cell(&mut self, index: u32) -> io::Result<()>;
    fn managed(&mut self, name: &str) -> Option<Managed>;
    fn manage(&mut self, name: &str, managed: bool) -> Result<(), String>;
    fn connect(&mut self, name: &str, connection: &str) -> Result<(), String>;
    fn wait(&mut self, time: Duration);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    pub address: MacAddr,
    /// The index of [`MONITOR`].
    pub monitor: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    /// The Wi-Fi is connected again.
    Connected,
    /// It was, and is not yet: the network may be out of reach.
    NotConnected,
    /// It was not before either.
    WasNotConnected,
}

/// An address of nobody's, new each time: the computer is not told by its own.
fn random_address() -> MacAddr {
    let [a, b, c, d, e, f, ..] = Uuid::new_v4().into_bytes();
    MacAddr([a & 0xfc | 2, b, c, d, e, f])
}

/// Takes the card, and gives it back when a step fails. The error is for the user.
pub fn take(ops: &mut dyn Ops, held: &Held, card: &Candidate) -> Result<Taken, String> {
    steps(ops, held, card).map_err(|error| match give_back(ops, held) {
        Ok(_) => error,
        Err(more) => format!("{error}\n{more}"),
    })
}

fn steps(ops: &mut dyn Ops, held: &Held, card: &Candidate) -> Result<Taken, String> {
    let Interface {
        index, name, wiphy, ..
    } = &card.station;
    let failed = |what: &str| {
        let what = what.to_owned();
        move |error: io::Error| format!("{what}: {error}")
    };
    let before = ops.state(*index).map_err(failed("reading the Wi-Fi"))?;
    let managed = ops.managed(name);
    let record = Record {
        boot: record::boot().map_err(failed("reading the boot's number"))?,
        station: name.clone(),
        up: before.up,
        connected: before.running,
        managed: managed.is_some(),
        connection: managed.as_ref().and_then(|m| m.connection.clone()),
    };
    held.write(&record)
        .map_err(failed("writing how the Wi-Fi was"))?;

    if managed.is_some() {
        ops.manage(name, false)?;
    }
    ops.set_up(*index, false)
        .map_err(failed("taking the Wi-Fi down"))?;
    let address = random_address();
    let mut add = |name, kind| {
        let index = ops.add(*wiphy, name, kind, address);
        let index = index.map_err(failed(&format!("making {name}")))?;
        ops.silence(index)
            .map_err(failed(&format!("setting up {name}")))?;
        Ok::<_, String>(index)
    };
    let cell = add(CELL, Kind::Cell)?;
    let monitor = add(MONITOR, Kind::Monitor)?;
    if managed.is_some() {
        // It takes any new interface for Wi-Fi of its own, but knows it only after a moment.
        let mut left = SOON;
        while let Err(error) = ops.manage(CELL, false) {
            if left == 0 {
                return Err(error);
            }
            left -= 1;
            ops.wait(TICK);
        }
        // It mostly never looks at this one, and says so.
        let _ = ops.manage(MONITOR, false);
    }
    let settle = if managed.is_some() { SETTLE } else { 0 };
    start_cell(ops, &card.station, cell, address, settle)?;
    ops.set_up(monitor, true)
        .map_err(failed("starting to listen"))?;
    Ok(Taken { address, monitor })
}

/// Has the cell on its channel. NetworkManager may have made a station of it, with another
/// address, and may be doing so still: then it is made a cell again.
fn start_cell(
    ops: &mut dyn Ops,
    station: &Interface,
    cell: u32,
    address: MacAddr,
    settle: u32,
) -> Result<(), String> {
    let mut error = "it does not start".to_owned();
    for _ in 0..TRIES {
        // Something else may have brought it back meanwhile.
        let now = ops.state(station.index);
        if now.map_err(|e| format!("reading the Wi-Fi: {e}"))?.up {
            return Err(format!("another program keeps turning {} on", station.name));
        }
        match begin_cell(ops, cell, address, settle) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => error = e.to_string(),
        }
        ops.wait(TICK * 10);
    }
    Err(format!("starting the ad-hoc cell on channel 6: {error}"))
}

/// Whether the cell came to be on its channel, and stayed there while things settled.
fn begin_cell(ops: &mut dyn Ops, index: u32, address: MacAddr, settle: u32) -> io::Result<bool> {
    let find = |ops: &mut dyn Ops| {
        let all = ops.interfaces()?;
        let cell = all.into_iter().find(|i| i.index == index);
        cell.ok_or_else(|| io::Error::other("it is gone"))
    };
    let is_ours = |cell: &Interface| cell.kind == Kind::Cell && cell.address == address;
    if !is_ours(&find(ops)?) {
        ops.set_up(index, false)?;
        ops.make_cell(index, address)?;
    }
    ops.set_up(index, true)?;
    match ops.join_cell(index) {
        Err(e) if e.raw_os_error() != Some(libc::EALREADY) => return Err(e),
        _ => {}
    }
    let mut stayed = 0;
    for _ in 0..SOON {
        let cell = find(ops)?;
        if !is_ours(&cell) {
            break;
        }
        if cell.frequency == Some(CHANNEL_MHZ) {
            if stayed == settle {
                return Ok(true);
            }
            stayed += 1;
        } else {
            stayed = 0;
        }
        ops.wait(TICK);
    }
    Ok(false)
}

/// Removes compote's interfaces, and puts the Wi-Fi back as the record says it was. It can be
/// done again after it was cut short, by another process too. The error is for the user, and
/// leaves the record for the next try.
pub fn give_back(ops: &mut dyn Ops, held: &Held) -> Result<Option<Back>, String> {
    let failed = |error: io::Error| format!("giving the Wi-Fi card back: {error}");
    let record = held.read().map_err(failed)?;
    let mut left = 0;
    let interfaces = loop {
        let all = ops.interfaces().map_err(failed)?;
        let ours = |i: &&Interface| [CELL, MONITOR].contains(&&*i.name);
        if !all.iter().any(|i| ours(&i)) {
            break all;
        }
        if left == SOON {
            return Err("giving the Wi-Fi card back: compote's interfaces do not go".into());
        }
        left += 1;
        for interface in all.iter().filter(ours) {
            // The kernel may be removing it already.
            let _ = ops.delete(interface.index);
        }
        ops.wait(TICK);
    };
    let Some(record) = record else {
        return Ok(None);
    };
    let is_station = |i: &&Interface| i.name == record.station && i.kind == Kind::Station;
    let Some(station) = interfaces.iter().find(is_station) else {
        // The card is gone, or was started anew: nothing of ours is left on it.
        held.clear().map_err(failed)?;
        return Ok(Some(Back::NotConnected));
    };
    if record.up {
        ops.set_up(station.index, true).map_err(failed)?;
    }
    if record.managed {
        ops.manage(&record.station, true)?;
    }
    let mut back = Back::WasNotConnected;
    if record.connected {
        back = Back::NotConnected;
        let mut is_connected = || {
            for _ in 0..CONNECT {
                if ops.state(station.index).is_ok_and(|s| s.running) {
                    return true;
                }
                ops.wait(TICK);
            }
            false
        };
        if is_connected() {
            back = Back::Connected;
        } else if let Some(connection) = &record.connection
            && ops.connect(&record.station, connection).is_ok()
        {
            back = Back::Connected;
        }
    }
    held.clear().map_err(failed)?;
    Ok(Some(back))
}

const NEW_LINK: u16 = 16;
const GET_LINK: u16 = 18;
const UP: u32 = 1;
const RUNNING: u32 = 0x40;
const ADDRESS: u16 = 1;
const FAMILIES: u16 = 26;
const INET6: u16 = 10;
/// How the kernel makes a link-local address; 1 is not at all.
const ADDRESS_MODE: u16 = 8;

/// The kernel's structure for a link, with nothing of it changed but the flags in `mask`.
pub fn link(index: u32, flags: u32, mask: u32, attrs: Attrs) -> Vec<u8> {
    let mut out = vec![0; 4];
    for word in [index, flags, mask] {
        out.extend(word.to_ne_bytes());
    }
    out.extend(attrs.0);
    out
}

pub fn read_state(link: &[u8]) -> Option<State> {
    let flags = u32::from_ne_bytes(*link.get(8..)?.first_chunk()?);
    Some(State {
        up: flags & UP != 0,
        running: flags & RUNNING != 0,
    })
}

/// This computer.
pub struct System {
    wifi: Nl80211,
    links: Socket,
}

impl System {
    pub fn open() -> io::Result<System> {
        Ok(System {
            wifi: Nl80211::open()?,
            links: Socket::route()?,
        })
    }
}

impl Ops for System {
    fn interfaces(&mut self) -> io::Result<Vec<Interface>> {
        self.wifi.interfaces()
    }

    fn abilities(&mut self, wiphy: u32) -> io::Result<Abilities> {
        self.wifi.abilities(wiphy)
    }

    fn state(&mut self, index: u32) -> io::Result<State> {
        let asked = link(index, 0, 0, Attrs::default());
        let found = self.links.request(GET_LINK, 0, &asked)?;
        let state = found.first().and_then(|m| read_state(m));
        state.ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn set_up(&mut self, index: u32, up: bool) -> io::Result<()> {
        let asked = link(index, u32::from(up) * UP, UP, Attrs::default());
        self.links.request(NEW_LINK, 0, &asked).map(drop)
    }

    fn silence(&mut self, index: u32) -> io::Result<()> {
        let mode = Attrs::default().bytes(ADDRESS_MODE, &[1]);
        let families = Attrs::default().nested(INET6, mode);
        let asked = link(index, 0, 0, Attrs::default().nested(FAMILIES, families));
        self.links.request(NEW_LINK, 0, &asked).map(drop)
    }

    fn add(&mut self, wiphy: u32, name: &str, kind: Kind, address: MacAddr) -> io::Result<u32> {
        self.wifi.add(wiphy, name, kind, address)
    }

    fn make_cell(&mut self, index: u32, address: MacAddr) -> io::Result<()> {
        self.wifi.make_cell(index)?;
        let address = Attrs::default().bytes(ADDRESS, &address.0);
        let asked = link(index, 0, 0, address);
        self.links.request(NEW_LINK, 0, &asked).map(drop)
    }

    fn delete(&mut self, index: u32) -> io::Result<()> {
        self.wifi.delete(index)
    }

    fn join_cell(&mut self, index: u32) -> io::Result<()> {
        self.wifi.join_cell(index)
    }

    fn managed(&mut self, name: &str) -> Option<Managed> {
        manager::managed(name)
    }

    fn manage(&mut self, name: &str, managed: bool) -> Result<(), String> {
        manager::manage(name, managed)
    }

    fn connect(&mut self, name: &str, connection: &str) -> Result<(), String> {
        manager::connect(name, connection)
    }

    fn wait(&mut self, time: Duration) {
        sleep(time);
    }
}
