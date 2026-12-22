//! AirDrop's part of mDNS (RFC 6762) and DNS-SD (RFC 6763): one service announced, and the one
//! that each peer announces.
//!
//! The records are those of owly's specification (section 5). Unverified: what an iPhone's
//! look like, for owly's captures have them blank.

use std::{collections::BTreeMap, io, net::Ipv6Addr};

use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{IpProtocol, Ipv6Packet, Ipv6Repr, UdpPacket, UdpRepr},
};

use super::State;
use crate::{Compression, awdl::MacAddr};

pub const PORT: u16 = 5353;
pub const GROUP: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb);

/// A name as DNS writes it, without compression and in lower case: at most 255 bytes.
pub type Name = Vec<u8>;

const MAX_NAME: usize = 255;
/// `_airdrop._tcp.local`.
const SERVICE: &[u8] = b"\x08_airdrop\x04_tcp\x05local\0";
const LOCAL: &[u8] = b"\x05local\0";

const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const ANY: u16 = 255;
const INTERNET: u16 = 1;
/// The top bit of a class: in a record, it replaces those known before; in a question, the
/// answer may go to the asker alone.
const TOP: u16 = 0x8000;
/// In the flags of a message.
const RESPONSE: u16 = 0x8000;
const AUTHORITATIVE: u16 = 0x0400;

/// How long records hold, in seconds: those that name the host, and the others.
const HOST_LIFE: u32 = 120;
const OTHER_LIFE: u32 = 4500;
/// A service is forgotten after this long without a word of it, whatever its records claim.
const MAX_LIFE: u32 = 120;

/// Links, files of several kinds in one transfer, and `/Discover`: what owly announces, and an
/// iPhone sends files to. Not DVZip (2), though a [`Receiver`](crate::Receiver) reads it: an
/// iPhone then sends gzip, which is less in doubt.
const FLAGS: u32 = 0x089;
const TAKES_DVZIP: u32 = 0x002;

/// The link sends a group's packet once, when most peers are there, so everything is said
/// several times, for as long as it holds.
const BURST: u8 = 3;
/// Not a divisor of the link's cycle, about 1 s, so that each copy meets another slot.
const IN_BURST: u64 = 300_000;
const BETWEEN_BURSTS: u64 = 5_000_000;
/// The least time between a message and one that is asked for.
const ANSWER: u64 = 250_000;

/// When a message is said.
#[derive(Default)]
pub struct Repeat {
    next: u64,
    /// In this burst.
    said: u8,
    last: Option<u64>,
}

impl Repeat {
    pub fn restart(&mut self, now: u64) {
        self.next = now;
        self.said = 0;
    }

    fn hasten(&mut self, now: u64) {
        let soon = self.last.map_or(now, |last| now.max(last + ANSWER));
        self.next = self.next.min(soon);
    }

    fn is_due(&mut self, now: u64) -> bool {
        if now < self.next {
            return false;
        }
        self.last = Some(now);
        self.said += 1;
        self.next = now + IN_BURST;
        if self.said >= BURST {
            self.said = 0;
            self.next = now + BETWEEN_BURSTS;
        }
        true
    }
}

/// What a peer announces. It speaks for itself only: its address is the one the link knows, and
/// a record of another node's is of no use.
#[derive(Default)]
pub struct Service {
    name: Option<Name>,
    /// With the time it is forgotten at.
    port: Option<(u16, u64)>,
    flags: Option<u32>,
}

pub struct Known {
    pub port: Option<u16>,
    pub compression: Compression,
}

impl Service {
    /// It has one service: another name is a new one.
    fn named(&mut self, name: &Name) -> &mut Service {
        if self.name.as_ref() != Some(name) {
            *self = Service {
                name: Some(name.clone()),
                ..Service::default()
            };
        }
        self
    }

    fn hear(&mut self, now: u64, record: &Record) {
        let name = match &record.data {
            Data::Pointer(to) if record.name == SERVICE => to,
            Data::Service(_) | Data::Text(_) => &record.name,
            _ => return,
        };
        if !is_instance(name) {
            return;
        }
        if record.life == 0 {
            if self.name.as_ref() == Some(name) {
                *self = Service::default();
            }
            return;
        }
        let service = self.named(name);
        match record.data {
            Data::Service(port) if port != 0 => {
                let life = u64::from(record.life.min(MAX_LIFE)) * 1_000_000;
                service.port = Some((port, now + life));
            }
            Data::Text(flags) => service.flags = flags,
            _ => {}
        }
    }
}

/// It is one label before [`SERVICE`].
fn is_instance(name: &[u8]) -> bool {
    let label = name.first().map_or(0, |&length| usize::from(length));
    label > 0 && name.get(1 + label..) == Some(SERVICE)
}

impl State {
    pub fn start_finding(&mut self) {
        self.finders += 1;
        self.query.restart(0);
    }

    /// The peers, with what is known of the service of each.
    pub fn services(&self) -> io::Result<BTreeMap<MacAddr, Known>> {
        if self.is_over {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let known = |service: &Service| Known {
            port: service.port.map(|(port, _)| port),
            compression: match service.flags {
                Some(flags) if flags & TAKES_DVZIP == 0 => Compression::Gzip,
                _ => Compression::DvZip,
            },
        };
        let peers = self.peers.iter();
        Ok(peers.map(|(&node, s)| (node, known(s))).collect())
    }

    pub fn say_goodbye(&mut self) {
        // One that nobody was there to hear.
        if self.announce.last.is_none() {
            return;
        }
        let message = self.announcement(self.announced_port, true);
        self.goodbye = Some((message, Repeat::default()));
    }

    pub fn hear_mdns(&mut self, now: u64, from: MacAddr, message: &[u8]) {
        let Some(message) = Message::read(message) else {
            return;
        };
        if message.is_response {
            if let Some(service) = self.peers.get_mut(&from) {
                let before = service.port.map(|(port, _)| port);
                for record in &message.records {
                    service.hear(now, record);
                }
                self.has_news |= before != service.port.map(|(port, _)| port);
            }
        } else if self.listening.is_some() && self.is_asked(&message) {
            self.announce.hasten(now);
        }
    }

    fn is_asked(&self, message: &Message) -> bool {
        let (instance, host) = (self.instance(), self.host());
        // Those who ask say what they know already.
        let is_known = message.records.iter().any(|r| {
            matches!(&r.data, Data::Pointer(to) if *to == instance) && r.life >= OTHER_LIFE / 2
        });
        message.questions.iter().any(|(name, kind)| {
            let any = *kind == ANY;
            (name == SERVICE && (any || *kind == PTR) && !is_known)
                || (*name == instance && (any || [SRV, TXT].contains(kind)))
                || (*name == host && (any || *kind == AAAA))
        })
    }

    /// The messages to send now.
    pub fn messages(&mut self, now: u64) -> Vec<Vec<u8>> {
        for service in self.peers.values_mut() {
            if service.port.is_some_and(|(_, end)| end <= now) {
                *service = Service::default();
                self.has_news = true;
            }
        }
        let mut messages = Vec::new();
        if self.peers.is_empty() {
            return messages;
        }
        if let Some(port) = self.listening
            && self.announce.is_due(now)
        {
            messages.push(self.announcement(port, false));
        }
        if let Some((message, repeat)) = &mut self.goodbye
            && repeat.is_due(now)
        {
            messages.push(message.clone());
            // The end of its only burst.
            if repeat.said == 0 {
                self.goodbye = None;
            }
        }
        if self.finders > 0 && self.query.is_due(now) {
            messages.push(self.question());
        }
        messages
    }

    pub fn next_message(&self) -> Option<u64> {
        if self.peers.is_empty() {
            return None;
        }
        let announce = self.listening.map(|_| self.announce.next);
        let query = (self.finders > 0).then_some(self.query.next);
        let goodbye = self.goodbye.as_ref().map(|(_, repeat)| repeat.next);
        let ends = self
            .peers
            .values()
            .filter_map(|s| s.port.map(|(_, end)| end));
        let times = [announce, query, goodbye].into_iter().flatten();
        times.chain(ends).min()
    }

    fn instance(&self) -> Name {
        [&[self.id.len() as u8], self.id.as_bytes(), SERVICE].concat()
    }

    /// Made of the same chance as the service, and not the name of the computer.
    fn host(&self) -> Name {
        [&[self.id.len() as u8], self.id.as_bytes(), LOCAL].concat()
    }

    fn question(&self) -> Vec<u8> {
        // Services that were named, and whose port is not known.
        let unknown = self.peers.values().filter(|s| s.port.is_none());
        let names = unknown.filter_map(|s| s.name.as_deref()).take(4);
        let mut out = Vec::new();
        let mut count = 1;
        out.extend([SERVICE, &PTR.to_be_bytes(), &INTERNET.to_be_bytes()].concat());
        for name in names {
            count += 1;
            out.extend([name, &SRV.to_be_bytes(), &INTERNET.to_be_bytes()].concat());
        }
        [&header(0, count, 0), &out[..]].concat()
    }

    /// The four records of the service; with a life of 0, they are withdrawn.
    fn announcement(&self, port: u16, is_over: bool) -> Vec<u8> {
        let (instance, host) = (self.instance(), self.host());
        let life = |life| if is_over { 0 } else { life };
        let flags = format!("flags={FLAGS}");
        let text = [&[flags.len() as u8], flags.as_bytes()].concat();
        let server = [&[0; 4], &port.to_be_bytes()[..], &host].concat();
        let address = self.address.link_local().octets();
        let mut out = header(RESPONSE | AUTHORITATIVE, 0, 4).to_vec();
        for (name, kind, class, life, data) in [
            // Others have a record of this name too, so it replaces none.
            (SERVICE, PTR, INTERNET, life(OTHER_LIFE), &instance[..]),
            (&instance, SRV, INTERNET | TOP, life(HOST_LIFE), &server),
            (&instance, TXT, INTERNET | TOP, life(OTHER_LIFE), &text),
            (&host, AAAA, INTERNET | TOP, life(HOST_LIFE), &address),
        ] {
            out.extend(name);
            out.extend(kind.to_be_bytes());
            out.extend(class.to_be_bytes());
            out.extend(life.to_be_bytes());
            out.extend((data.len() as u16).to_be_bytes());
            out.extend(data);
        }
        out
    }
}

fn header(flags: u16, questions: u16, answers: u16) -> [u8; 12] {
    let mut out = [0; 12];
    out[2..4].copy_from_slice(&flags.to_be_bytes());
    out[4..6].copy_from_slice(&questions.to_be_bytes());
    out[6..8].copy_from_slice(&answers.to_be_bytes());
    out
}

/// The packet that says this message to everyone.
pub fn packet(from: MacAddr, message: &[u8]) -> Vec<u8> {
    let udp = UdpRepr {
        src_port: PORT,
        dst_port: PORT,
    };
    let ip = Ipv6Repr {
        src_addr: from.link_local(),
        dst_addr: GROUP,
        next_header: IpProtocol::Udp,
        payload_len: udp.header_len() + message.len(),
        hop_limit: 255,
    };
    let mut out = vec![0; ip.buffer_len() + ip.payload_len];
    ip.emit(&mut Ipv6Packet::new_unchecked(&mut out[..]));
    udp.emit(
        &mut UdpPacket::new_unchecked(&mut out[ip.buffer_len()..]),
        &ip.src_addr.into(),
        &ip.dst_addr.into(),
        message.len(),
        |payload| payload.copy_from_slice(message),
        &ChecksumCapabilities::default(),
    );
    out
}

struct Message {
    is_response: bool,
    /// The name and the type of each.
    questions: Vec<(Name, u16)>,
    /// Of every section.
    records: Vec<Record>,
}

struct Record {
    name: Name,
    life: u32,
    data: Data,
}

enum Data {
    Pointer(Name),
    /// Its port.
    Service(u16),
    /// The flags in it.
    Text(Option<u32>),
    Other,
}

impl Message {
    /// `None` when it is malformed. The counts it gives reserve nothing: each question and each
    /// record takes some of its bytes, of which a packet has 1500 at most.
    fn read(bytes: &[u8]) -> Option<Message> {
        let mut r = Reader { bytes, at: 0 };
        r.u16()?;
        let flags = r.u16()?;
        let questions = r.u16()?;
        let records = u32::from(r.u16()?) + u32::from(r.u16()?) + u32::from(r.u16()?);
        // Neither another operation than a query, nor an error.
        if flags & 0x780f != 0 {
            return None;
        }
        let mut message = Message {
            is_response: flags & RESPONSE != 0,
            questions: Vec::new(),
            records: Vec::new(),
        };
        for _ in 0..questions {
            let (name, kind, class) = (r.name()?, r.u16()?, r.u16()?);
            if class & !TOP == INTERNET {
                message.questions.push((name, kind));
            }
        }
        for _ in 0..records {
            let (name, kind, class, life) = (r.name()?, r.u16()?, r.u16()?, r.u32()?);
            let length = usize::from(r.u16()?);
            let start = r.at;
            let end = start + length;
            let data = r.take(length)?;
            let data = match kind {
                PTR | SRV => {
                    // The name in it may point to one before it, so it is read in its place.
                    let mut inner = Reader {
                        bytes: &bytes[..end],
                        at: start,
                    };
                    let data = if kind == PTR {
                        Data::Pointer(inner.name()?)
                    } else {
                        inner.take(4)?; // priority and weight
                        let port = inner.u16()?;
                        inner.name()?;
                        Data::Service(port)
                    };
                    if inner.at != end {
                        return None;
                    }
                    data
                }
                TXT => Data::Text(flags_in(data)),
                _ => Data::Other,
            };
            if class & !TOP == INTERNET {
                message.records.push(Record { name, life, data });
            }
        }
        Some(message)
    }
}

/// The value of `flags` among the strings of a TXT record.
fn flags_in(mut text: &[u8]) -> Option<u32> {
    while let Some((&length, rest)) = text.split_first() {
        let (string, rest) = rest.split_at_checked(length.into())?;
        if let Some(value) = string.strip_prefix(b"flags=") {
            return std::str::from_utf8(value).ok()?.parse().ok();
        }
        text = rest;
    }
    None
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let taken = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(taken)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    /// Each pointer has to lead before the part of the name it ends, so this has an end.
    fn name(&mut self) -> Option<Name> {
        let mut name = Name::new();
        let (mut at, mut part) = (self.at, self.at);
        let mut after = None;
        loop {
            let length = *self.bytes.get(at)?;
            match length >> 6 {
                0 => {
                    let end = at + 1 + usize::from(length);
                    let label = self.bytes.get(at..end)?;
                    if name.len() + label.len() > MAX_NAME {
                        return None;
                    }
                    // A length is under 64: no letter.
                    name.extend(label.iter().map(u8::to_ascii_lowercase));
                    at = end;
                    if length == 0 {
                        break;
                    }
                }
                3 => {
                    let low = *self.bytes.get(at + 1)?;
                    let to = usize::from(length & 0x3f) << 8 | usize::from(low);
                    after.get_or_insert(at + 2);
                    if to >= part {
                        return None;
                    }
                    (at, part) = (to, to);
                }
                _ => return None,
            }
        }
        self.at = after.unwrap_or(at);
        Some(name)
    }
}
