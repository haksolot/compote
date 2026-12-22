//! nl80211, where the kernel tells of its Wi-Fi cards and their interfaces, and makes them.

use std::io;

use super::netlink::{Attrs, DUMP, Generic, as_text, as_u32, attr, attrs};
use crate::awdl::MacAddr;

const GET_WIPHY: u8 = 1;
const GET_INTERFACE: u8 = 5;
const SET_INTERFACE: u8 = 6;
const NEW_INTERFACE: u8 = 7;
const DEL_INTERFACE: u8 = 8;
const JOIN_IBSS: u8 = 43;

const WIPHY: u16 = 1;
const INDEX: u16 = 3;
const NAME: u16 = 4;
const TYPE: u16 = 5;
const MAC: u16 = 6;
const BEACON_INTERVAL: u16 = 12;
const BANDS: u16 = 22;
const TYPES: u16 = 32;
const FREQUENCY: u16 = 38;
const CHANNEL_TYPE: u16 = 39;
const SSID: u16 = 52;
const FIXED: u16 = 60;
const SPLIT: u16 = 174;
const SOCKET_OWNER: u16 = 204;

/// Of a band: its frequencies. Of one: itself, and why nothing may be sent on it.
const FREQUENCIES: u16 = 1;
const MEGAHERTZ: u16 = 1;
const DISABLED: u16 = 2;
const NO_INITIATIVE: u16 = 3;
const RADAR: u16 = 5;

const HT20: u32 = 1;

/// The only channel compote uses, 6: every country allows it, and Intel's cards forget theirs
/// when their station goes down.
pub const CHANNEL: u8 = 6;
pub const CHANNEL_MHZ: u32 = 2437;

/// The network that every AWDL frame names. A cell of this name has the card take them, and
/// acknowledge those to its address.
const BSSID: [u8; 6] = [0x00, 0x25, 0x00, 0xff, 0x94, 0x73];
/// Of the cell. Its beacons say it, nobody joins it.
const CELL_SSID: &[u8] = b"compote";
/// In TU, the most the kernel takes: nobody needs the beacons.
const CELL_BEACON: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cell,
    Station,
    Monitor,
    Other,
}

impl Kind {
    fn of(number: u32) -> Kind {
        match number {
            1 => Kind::Cell,
            2 => Kind::Station,
            6 => Kind::Monitor,
            _ => Kind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub index: u32,
    pub name: String,
    pub kind: Kind,
    pub wiphy: u32,
    pub address: MacAddr,
    /// The channel it is on, in MHz, while it is on one.
    pub frequency: Option<u32>,
}

impl Interface {
    /// `None` for what has no network interface, as a P2P device.
    pub fn read(message: &[u8]) -> Option<Interface> {
        let number = |kind| attr(message, kind).and_then(as_u32);
        Some(Interface {
            index: number(INDEX)?,
            name: as_text(attr(message, NAME)?),
            kind: Kind::of(number(TYPE)?),
            wiphy: number(WIPHY)?,
            address: MacAddr(attr(message, MAC)?.try_into().ok()?),
            frequency: number(FREQUENCY),
        })
    }
}

/// What a card can do, of what compote needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Abilities {
    pub cell: bool,
    pub monitor: bool,
    /// It may send on [`CHANNEL`].
    pub channel: bool,
}

impl Abilities {
    /// The kernel tells of a card in several messages.
    pub fn read(messages: &[Vec<u8>]) -> Abilities {
        let mut found = Abilities::default();
        for message in messages {
            for (kind, _) in attr(message, TYPES).into_iter().flat_map(attrs) {
                found.cell |= Kind::of(kind.into()) == Kind::Cell;
                found.monitor |= Kind::of(kind.into()) == Kind::Monitor;
            }
            let bands = attr(message, BANDS).into_iter().flat_map(attrs);
            let lists = bands.filter_map(|(_, band)| attr(band, FREQUENCIES));
            for (_, frequency) in lists.flat_map(attrs) {
                let is = |kind| attr(frequency, kind).is_some();
                let ours = attr(frequency, MEGAHERTZ).and_then(as_u32) == Some(CHANNEL_MHZ);
                found.channel |= ours && !is(DISABLED) && !is(NO_INITIATIVE) && !is(RADAR);
            }
        }
        found
    }
}

/// The kernel removes the interface when the socket it was asked on closes, so also when the
/// process is killed.
pub fn new_interface(wiphy: u32, name: &str, kind: Kind, address: MacAddr) -> Attrs {
    let number = match kind {
        Kind::Cell => 1,
        _ => 6,
    };
    Attrs::default()
        .u32(WIPHY, wiphy)
        .text(NAME, name)
        .u32(TYPE, number)
        .bytes(MAC, &address.0)
        .flag(SOCKET_OWNER)
}

/// An iPhone sends at the rates of 802.11n, so the cell has them.
pub fn join_cell(index: u32) -> Attrs {
    Attrs::default()
        .u32(INDEX, index)
        .bytes(SSID, CELL_SSID)
        .u32(FREQUENCY, CHANNEL_MHZ)
        .u32(CHANNEL_TYPE, HT20)
        .flag(FIXED)
        .bytes(MAC, &BSSID)
        .u32(BEACON_INTERVAL, CELL_BEACON)
}

pub struct Nl80211(Generic);

impl Nl80211 {
    pub fn open() -> io::Result<Nl80211> {
        Generic::open("nl80211").map(Nl80211)
    }

    pub fn interfaces(&mut self) -> io::Result<Vec<Interface>> {
        let found = self.0.request(GET_INTERFACE, DUMP, Attrs::default())?;
        Ok(found.iter().filter_map(|m| Interface::read(m)).collect())
    }

    pub fn abilities(&mut self, wiphy: u32) -> io::Result<Abilities> {
        let asked = Attrs::default().u32(WIPHY, wiphy).flag(SPLIT);
        let mut found = self.0.request(GET_WIPHY, DUMP, asked)?;
        found.retain(|m| attr(m, WIPHY).and_then(as_u32) == Some(wiphy));
        Ok(Abilities::read(&found))
    }

    pub fn add(&mut self, wiphy: u32, name: &str, kind: Kind, address: MacAddr) -> io::Result<u32> {
        let asked = new_interface(wiphy, name, kind, address);
        let found = self.0.request(NEW_INTERFACE, 0, asked)?;
        let index = found.iter().find_map(|m| attr(m, INDEX).and_then(as_u32));
        index.ok_or_else(|| io::Error::other("the kernel does not say which it made"))
    }

    /// Makes a cell of an interface that is down.
    pub fn make_cell(&mut self, index: u32) -> io::Result<()> {
        let asked = Attrs::default().u32(INDEX, index).u32(TYPE, 1);
        self.0.request(SET_INTERFACE, 0, asked).map(drop)
    }

    pub fn delete(&mut self, index: u32) -> io::Result<()> {
        let asked = Attrs::default().u32(INDEX, index);
        self.0.request(DEL_INTERFACE, 0, asked).map(drop)
    }

    pub fn join_cell(&mut self, index: u32) -> io::Result<()> {
        self.0.request(JOIN_IBSS, 0, join_cell(index)).map(drop)
    }
}
