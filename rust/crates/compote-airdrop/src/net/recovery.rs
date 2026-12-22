//! Sends again what TCP lost, before TCP does.
//!
//! smoltcp ignores the selective acknowledgements it gets: it sends one lost segment again for
//! each round trip, or waits for a timer that starts at 1 s, and doubles without coming back
//! while segments keep being lost. A connection would stall, then die, with 1 segment in 100
//! lost. So the segments on their way are kept here, and those that were passed by later ones
//! are sent again as they were, which any TCP takes.

use std::collections::VecDeque;

use smoltcp::wire::{Ipv6Packet, TcpPacket, TcpSeqNumber};

use crate::awdl::MacAddr;

/// A segment is lost when as many that were sent after it have arrived.
const PASSED: u64 = 3;
/// How many are sent again when nothing is heard any more.
const PROBE: usize = 4;
/// The least and the most time before that.
const MIN_WAIT: u64 = 100_000;
const MAX_WAIT: u64 = 2_000_000;

/// Another end of a connection, and the port of ours.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub peer: MacAddr,
    pub remote: u16,
    pub local: u16,
}

#[derive(Default)]
pub struct Recovery(Vec<Flight>);

/// The segments of a connection that were not acknowledged. TCP keeps their data too, so there
/// are no more of them than fit in its buffer.
struct Flight {
    key: Key,
    segments: VecDeque<Segment>,
    /// Counts what is sent.
    order: u64,
    /// That of the last to have arrived.
    arrived: u64,
    /// Smoothed, in microseconds.
    round_trip: u64,
    wait: u64,
    probe_at: u64,
}

struct Segment {
    start: u32,
    end: u32,
    packet: Vec<u8>,
    order: u64,
    at: u64,
    again: bool,
    arrived: bool,
}

/// Sequence numbers start again after 2^32.
fn is_after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

impl Flight {
    fn arrive(&mut self, now: u64, order: u64, at: u64, again: bool) {
        self.arrived = self.arrived.max(order);
        // Which of its copies arrived is not known.
        if !again {
            let round_trip = now.saturating_sub(at);
            self.round_trip = match self.round_trip {
                0 => round_trip,
                smoothed => (smoothed * 7 + round_trip) / 8,
            };
        }
        self.wait = (2 * self.round_trip + MIN_WAIT).min(MAX_WAIT);
        self.probe_at = now + self.wait;
    }

    fn add(&mut self, now: u64, start: u32, end: u32, packet: Vec<u8>) {
        let before = self.segments.len();
        // TCP sends again what it cuts as it likes.
        let apart = |s: &Segment| !is_after(s.end, start) || !is_after(end, s.start);
        self.segments.retain(apart);
        let segment = Segment {
            start,
            end,
            packet,
            order: self.order,
            at: now,
            again: self.segments.len() != before,
            arrived: false,
        };
        let place = self.segments.partition_point(|s| is_after(start, s.start));
        self.segments.insert(place, segment);
    }

    /// Those that `is_lost` picks, sent again.
    fn again(&mut self, most: usize, is_lost: impl Fn(&Segment) -> bool) -> Vec<Vec<u8>> {
        let mut packets = Vec::new();
        for segment in self
            .segments
            .iter_mut()
            .filter(|s| !s.arrived && is_lost(s))
        {
            if packets.len() == most {
                break;
            }
            self.order += 1;
            segment.order = self.order;
            segment.again = true;
            packets.push(segment.packet.clone());
        }
        packets
    }
}

impl Recovery {
    /// TCP sends this packet.
    pub fn sent(&mut self, now: u64, packet: &[u8]) {
        let Some((peer, tcp)) = read(packet, |ip| ip.dst_addr().octets()) else {
            return;
        };
        let key = Key {
            peer,
            remote: tcp.dst_port(),
            local: tcp.src_port(),
        };
        let start = tcp.seq_number().0 as u32;
        let length = tcp.payload().len() as u32;
        let end = start.wrapping_add(length);
        if tcp.syn() || tcp.rst() || (length == 0 && !tcp.fin()) {
            return;
        }
        let at = self.0.iter().position(|f| f.key == key);
        let at = at.unwrap_or_else(|| {
            self.0.push(Flight {
                key,
                segments: VecDeque::new(),
                order: 0,
                arrived: 0,
                round_trip: 0,
                wait: MAX_WAIT / 2,
                probe_at: 0,
            });
            self.0.len() - 1
        });
        let flight = &mut self.0[at];
        if flight.segments.is_empty() {
            flight.probe_at = now + flight.wait;
        }
        flight.order += 1;
        if length > 0 {
            flight.add(now, start, end, packet.to_vec());
        }
        if tcp.fin() {
            // By itself: smoltcp does not take the end of a connection with data that it has,
            // and can forget to send it again.
            let end_only = end_only(packet, &tcp, end);
            flight.add(now, end, end.wrapping_add(1), end_only);
        }
    }

    /// A packet for TCP was heard. What to send again.
    pub fn heard(&mut self, now: u64, packet: &[u8]) -> Vec<Vec<u8>> {
        let Some((peer, tcp)) = read(packet, |ip| ip.src_addr().octets()) else {
            return Vec::new();
        };
        let key = Key {
            peer,
            remote: tcp.src_port(),
            local: tcp.dst_port(),
        };
        let Some(flight) = self.0.iter_mut().find(|f| f.key == key) else {
            return Vec::new();
        };
        let last = flight.segments.back().map(|s| s.end);
        let (true, Some(last)) = (tcp.ack(), last) else {
            return Vec::new();
        };
        let ack = tcp.ack_number().0 as u32;
        if is_after(ack, last) {
            return Vec::new();
        }
        let ranges = tcp.selective_ack_ranges().unwrap_or_default();
        let has_arrived = |s: &Segment| {
            let in_range =
                |&(from, to): &(u32, u32)| !is_after(from, s.start) && !is_after(s.end, to);
            !is_after(s.end, ack) || ranges.iter().flatten().any(in_range)
        };
        let mut news = Vec::new();
        for segment in &mut flight.segments {
            if !segment.arrived && has_arrived(segment) {
                segment.arrived = true;
                news.push((segment.order, segment.at, segment.again));
            }
        }
        for (order, at, again) in news {
            flight.arrive(now, order, at, again);
        }
        flight.segments.retain(|s| is_after(s.end, ack));
        let arrived = flight.arrived;
        flight.again(usize::MAX, |s| s.order + PASSED <= arrived)
    }

    /// What to send again because nothing was heard of it for long.
    pub fn due(&mut self, now: u64) -> Vec<Vec<u8>> {
        let late = |f: &&mut Flight| !f.segments.is_empty() && f.probe_at <= now;
        let packets = self.0.iter_mut().filter(late).flat_map(|flight| {
            flight.wait = (flight.wait * 2).min(MAX_WAIT);
            flight.probe_at = now + flight.wait;
            flight.again(PROBE, |_| true)
        });
        packets.collect()
    }

    pub fn next(&self) -> Option<u64> {
        let waiting = self.0.iter().filter(|f| !f.segments.is_empty());
        waiting.map(|f| f.probe_at).min()
    }

    /// Forgets the connections that are no more.
    pub fn keep(&mut self, is_open: impl Fn(&Key) -> bool) {
        self.0.retain(|f| is_open(&f.key));
    }
}

fn read(
    packet: &[u8],
    address: impl Fn(&Ipv6Packet<&[u8]>) -> [u8; 16],
) -> Option<(MacAddr, TcpPacket<&[u8]>)> {
    let ip = Ipv6Packet::new_checked(packet).ok()?;
    let peer = MacAddr::of_ipv6(&address(&ip))?;
    let tcp = TcpPacket::new_checked(ip.payload()).ok()?;
    Some((peer, tcp))
}

/// The end of the connection that this packet says, without its data.
fn end_only(packet: &[u8], tcp: &TcpPacket<&[u8]>, at: u32) -> Vec<u8> {
    let length = packet.len() - tcp.payload().len();
    let mut out = packet[..length].to_vec();
    let mut ip = Ipv6Packet::new_unchecked(&mut out[..]);
    ip.set_payload_len(tcp.header_len().into());
    let (from, to) = (ip.src_addr().into(), ip.dst_addr().into());
    let mut tcp = TcpPacket::new_unchecked(ip.payload_mut());
    tcp.set_seq_number(TcpSeqNumber(at as i32));
    tcp.set_psh(false);
    tcp.fill_checksum(&from, &to);
    out
}
