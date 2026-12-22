//! 802.11 frames, from the MAC header on and without the FCS: AWDL's action frames, and data
//! frames with one packet or an aggregate of them.
//!
//! Checked against an iPhone's frames: both headers, and a data frame with and without a
//! quality of service. Unverified: the aggregate (A-MSDU), which is in no capture we have.

use std::{fmt, net::Ipv6Addr};

use super::{Malformed, Reader};

/// An 802.11 address.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MacAddr(pub [u8; 6]);

impl MacAddr {
    const BROADCAST: MacAddr = MacAddr([0xff; 6]);

    /// It names a group of nodes, or everyone.
    pub(crate) fn is_group(self) -> bool {
        self.0[0] & 1 != 0
    }

    /// The IPv6 address that a node of AWDL makes from its own.
    pub fn link_local(self) -> Ipv6Addr {
        let [a, b, c, d, e, f] = self.0;
        let node = [a ^ 2, b, c, 0xff, 0xfe, d, e, f];
        Ipv6Addr::from_bits(0xfe80 << 112 | u128::from(u64::from_be_bytes(node)))
    }

    /// Where a packet to this IPv6 address goes: a link-local address holds its node's MAC
    /// address, and a multicast one names a group. `None` for any other.
    pub(crate) fn of_ipv6(address: &[u8; 16]) -> Option<MacAddr> {
        match *address {
            [0xff, .., a, b, c, d] => Some(MacAddr([0x33, 0x33, a, b, c, d])),
            [0xfe, 0x80, 0, 0, 0, 0, 0, 0, a, b, c, 0xff, 0xfe, d, e, f] => {
                Some(MacAddr([a ^ 2, b, c, d, e, f]))
            }
            _ => None,
        }
    }
}

impl fmt::Display for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

impl fmt::Debug for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The largest frame read: more than the largest aggregate of 802.11n.
const MAX_FRAME: usize = 8192;
/// The most packets in an aggregate, read or written.
pub const MAX_PACKETS: usize = 16;

/// The network that every AWDL frame names.
const BSSID: MacAddr = MacAddr([0x00, 0x25, 0x00, 0xff, 0x94, 0x73]);
/// The first byte of the frame control: the type and subtype, with version 0.
const ACTION: u8 = 0xd0;
const DATA: u8 = 0x08;
const QOS_DATA: u8 = 0x88;
/// In the second one: to or from an access point, more fragments, encrypted.
const NOT_OURS: u8 = 0x01 | 0x02 | 0x04 | 0x40;
/// There too: a quality of service data frame has 4 more bytes of control.
const MORE_CONTROL: u8 = 0x80;
/// In the quality of service: the frame is an aggregate.
const AGGREGATE: u8 = 0x80;

/// Vendor-specific, Apple, AWDL, version 1.0.
const AWDL_ACTION: [u8; 6] = [127, 0x00, 0x17, 0xf2, 8, 0x10];
/// LLC and SNAP with Apple's OUI, then AWDL's own mark.
const AWDL_DATA: [u8; 10] = [0xaa, 0xaa, 0x03, 0x00, 0x17, 0xf2, 0x08, 0x00, 0x03, 0x04];
const IPV6: [u8; 2] = [0x86, 0xdd];

/// The kinds of beacon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The periodic synchronization frame.
    Periodic = 0,
    /// The master indication frame, which says more. A node sends one before it is a peer.
    Master = 3,
}

pub enum Frame<'a> {
    Beacon {
        from: MacAddr,
        kind: Kind,
        fields: &'a [u8],
    },
    Data {
        from: MacAddr,
        packets: Vec<Packet<'a>>,
    },
}

#[cfg(target_os = "linux")]
impl Frame<'_> {
    /// The node that sent it, or that it says did.
    pub fn from(&self) -> MacAddr {
        match self {
            Frame::Beacon { from, .. } | Frame::Data { from, .. } => *from,
        }
    }
}

pub struct Packet<'a> {
    pub to: MacAddr,
    /// IPv6, as long as its own header says.
    pub data: &'a [u8],
}

/// Reads a frame. `None` when it is not AWDL's: a radio hears everything on its channel.
pub fn read(frame: &[u8]) -> Result<Option<Frame<'_>>, Malformed> {
    let mut r = Reader(frame);
    let [kind, flags] = r.array()?;
    if !matches!(kind, ACTION | DATA | QOS_DATA) || flags & NOT_OURS != 0 {
        return Ok(None);
    }
    if frame.len() > MAX_FRAME {
        return Err(Malformed("too long"));
    }
    r.u16()?; // duration
    let (to, from, network) = (r.mac()?, r.mac()?, r.mac()?);
    let fragment = r.u16()? & 0xf;
    if network != BSSID || fragment != 0 {
        return Ok(None);
    }
    if from.is_group() {
        return Err(Malformed("sent by a group"));
    }
    if kind == ACTION {
        if !r.0.starts_with(&AWDL_ACTION) {
            return Ok(None);
        }
        r.bytes(AWDL_ACTION.len())?;
        let kind = match r.u8()? {
            0 => Kind::Periodic,
            3 => Kind::Master,
            _ => return Ok(None),
        };
        // A reserved byte, then the sender's clock when the frame was sent and when it was
        // meant to be.
        r.bytes(1 + 4 + 4)?;
        let fields = r.0;
        return Ok(Some(Frame::Beacon { from, kind, fields }));
    }
    let mut aggregate = false;
    if kind == QOS_DATA {
        aggregate = r.u8()? & AGGREGATE != 0;
        r.u8()?;
        if flags & MORE_CONTROL != 0 {
            r.bytes(4)?;
        }
    }
    let mut packets = Vec::new();
    if !aggregate {
        packets.extend(packet(to, r.0)?);
        return Ok(Some(Frame::Data { from, packets }));
    }
    for n in 0.. {
        if n == MAX_PACKETS {
            return Err(Malformed("too many packets in an aggregate"));
        }
        let (to, by) = (r.mac()?, r.mac()?);
        let length = usize::from(u16::from_be_bytes(r.array()?));
        let body = r.bytes(length)?;
        if by != from {
            return Err(Malformed("a packet in another node's name"));
        }
        packets.extend(packet(to, body)?);
        if r.0.is_empty() {
            break;
        }
        r.bytes(padding(length))?;
        if r.0.is_empty() {
            break;
        }
    }
    Ok(Some(Frame::Data { from, packets }))
}

/// The zeros after a packet of an aggregate, before the next.
fn padding(length: usize) -> usize {
    (14 + length).next_multiple_of(4) - (14 + length)
}

/// The packet after AWDL's data header, `None` when it is not IPv6.
fn packet(to: MacAddr, body: &[u8]) -> Result<Option<Packet<'_>>, Malformed> {
    let mut r = Reader(body);
    if r.array()? != AWDL_DATA {
        return Err(Malformed("not AWDL's data header"));
    }
    r.bytes(2 + 2)?; // its sequence number, and padding
    if r.array()? != IPV6 {
        return Ok(None);
    }
    let length = ipv6_length(r.0).ok_or(Malformed("not an IPv6 packet"))?;
    let data = r.bytes(length)?;
    Ok(Some(Packet { to, data }))
}

/// What an IPv6 header says of the length of its packet.
pub fn ipv6_length(packet: &[u8]) -> Option<usize> {
    let header: &[u8; 40] = packet.first_chunk()?;
    let length = usize::from(u16::from_be_bytes([header[4], header[5]]));
    (header[0] >> 4 == 6).then_some(40 + length)
}

/// Writes frames, each with the next sequence number.
pub struct Writer {
    from: MacAddr,
    /// Of 802.11: 12 bits.
    frames: u16,
    /// Of AWDL: one for each packet.
    packets: u16,
}

impl Writer {
    pub fn new(from: MacAddr) -> Writer {
        Writer {
            from,
            frames: 0,
            packets: 0,
        }
    }

    fn header(&mut self, kind: u8, to: MacAddr) -> Vec<u8> {
        let mut out = vec![kind, 0, 0, 0];
        for address in [to, self.from, BSSID] {
            out.extend(address.0);
        }
        out.extend((self.frames << 4).to_le_bytes());
        self.frames = self.frames.wrapping_add(1);
        out
    }

    /// `now` is the sender's clock; receivers use only what `fields` say of the schedule.
    pub fn beacon(&mut self, kind: Kind, now: u64, fields: &[u8]) -> Vec<u8> {
        let mut out = self.header(ACTION, MacAddr::BROADCAST);
        out.extend(AWDL_ACTION);
        out.extend([kind as u8, 0]);
        out.extend((now as u32).to_le_bytes());
        out.extend((now as u32).to_le_bytes());
        out.extend(fields);
        out
    }

    /// One frame for these packets, an aggregate when there are several.
    pub fn data(&mut self, to: MacAddr, packets: &[Vec<u8>]) -> Vec<u8> {
        if let [packet] = packets {
            let mut out = self.header(DATA, to);
            self.packet(&mut out, packet);
            return out;
        }
        let mut out = self.header(QOS_DATA, to);
        out.extend([AGGREGATE, 0]);
        for (n, packet) in packets.iter().enumerate() {
            if n > 0 {
                let before = DATA_HEADER + packets[n - 1].len();
                out.resize(out.len() + padding(before), 0);
            }
            out.extend(to.0);
            out.extend(self.from.0);
            out.extend(((DATA_HEADER + packet.len()) as u16).to_be_bytes());
            self.packet(&mut out, packet);
        }
        out
    }

    fn packet(&mut self, out: &mut Vec<u8>, packet: &[u8]) {
        out.extend(AWDL_DATA);
        out.extend(self.packets.to_le_bytes());
        out.extend([0, 0]);
        out.extend(IPV6);
        out.extend(packet);
        self.packets = self.packets.wrapping_add(1);
    }
}

/// What comes before a packet: LLC, SNAP and AWDL's header.
const DATA_HEADER: usize = 16;

/// The most bytes that a packet of this length takes in an aggregate.
pub fn aggregated(length: usize) -> usize {
    14 + DATA_HEADER + length + 3
}
