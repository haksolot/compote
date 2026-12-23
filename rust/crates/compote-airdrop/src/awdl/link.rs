//! A node: its peers, its queues, and what it sends when.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
};

use super::{
    MacAddr, Malformed,
    beacon::{Beacon, Own, PERIOD},
    election::{Claim, elect},
    frame::{self, Frame, Kind, Writer},
    schedule::{self, SLOT, SLOTS, Schedule, Slots, TU, serves},
};

/// A Wi-Fi card on the link's channel, that hears AWDL's frames and sends ours as they are.
pub trait Radio {
    /// Sends a frame, which starts at its MAC header and has no FCS, as soon as the air is free.
    fn send(&mut self, frame: &[u8]) -> io::Result<()>;

    /// The next frame heard, in the same form, with the time it was heard at on the clock that
    /// [`Link`] is given. `None`, at once, when there is none. Frames that are not AWDL's may be
    /// among them.
    fn receive(&mut self) -> io::Result<Option<(u64, Vec<u8>)>>;
}

/// So that a radio can be lent to a link, and given back after it.
impl<R: Radio> Radio for &mut R {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        (**self).send(frame)
    }

    fn receive(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        (**self).receive()
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// The node's address, and the one its card acknowledges frames for. Its IPv6 address is
    /// made from it.
    pub address: MacAddr,
    /// The host name, without `.local`: 1 to 63 bytes.
    pub name: String,
    /// The channel the radio is on: 6, 44 or 149.
    pub channel: u8,
    /// The slots of the cycle, one bit for each, in which the radio is there for the peers.
    pub slots: u16,
    /// The node with the best metric is the master. An iPhone's was 525 in the captures we have.
    pub metric: u32,
    /// Send several packets in one frame when they wait for the same peer. Unverified: no
    /// capture shows that an iPhone accepts it.
    pub aggregate: bool,
}

impl Config {
    /// In every slot, with the metric of a node that would rather follow.
    pub fn new(address: MacAddr, name: &str, channel: u8) -> Config {
        Config {
            address,
            name: name.into(),
            channel,
            slots: Slots::MAX,
            metric: 60,
            aggregate: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Packets can go to this node, and come from it.
    PeerJoined(MacAddr),
    PeerLeft(MacAddr),
    /// An IPv6 packet, to us or to a group. `from` is the node that sent it, or that says so;
    /// the packet may name another source.
    Packet {
        from: MacAddr,
        packet: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("not an IPv6 packet of at most {MAX_PACKET} bytes")]
    NotAPacket,
    #[error("no peer has this address")]
    NoPeer,
    #[error("too many packets are waiting")]
    Full,
}

/// The largest packet carried.
const MAX_PACKET: usize = 1500;
const MAX_PEERS: usize = 32;
/// For each peer, and for groups.
const MAX_QUEUE: usize = 64;
/// How long a packet waits for a slot: near two cycles.
const PACKET_LIFE: u64 = 2_000_000;
/// How long a peer may be silent.
const PEER_LIFE: u64 = 5_000_000;
/// How far from a slot that is not shared a packet stays, for clocks that differ.
const GUARD: u32 = 3 * TU as u32;
/// The largest aggregate that every card with 802.11n takes.
const MAX_AGGREGATE: usize = 3839;
/// How much air time the radio is given in advance: enough for it not to idle until the next
/// call, and little enough that it is sent in the slot it was meant for.
const AHEAD: u64 = 4000;
/// Frames read in one call, so that a busy air does not keep it from returning.
const MAX_FRAMES: usize = 64;

/// The time a frame is taken to need: at 24 Mb/s, with its preamble and acknowledgement.
/// The radio's true rate is not known here. A slower one delays the end of the last frames of
/// a slot.
fn air_time(length: usize) -> u32 {
    100 + length as u32 / 3
}

struct Peer {
    heard: u64,
    /// It sent a master beacon.
    announced: bool,
    versioned: bool,
    claim: Option<Claim>,
    /// Those it spends on our channel.
    slots: Slots,
    queue: Queue,
}

impl Peer {
    /// It said enough to be followed and sent to.
    fn joined(&self) -> bool {
        self.announced && self.versioned
    }
}

/// Packets that wait, with the time at which each is given up.
#[derive(Default)]
struct Queue(VecDeque<(u64, Vec<u8>)>);

impl Queue {
    fn push(&mut self, now: u64, packet: &[u8]) -> Result<(), SendError> {
        self.expire(now);
        if self.0.len() == MAX_QUEUE {
            return Err(SendError::Full);
        }
        let end = now.saturating_add(PACKET_LIFE);
        self.0.push_back((end, packet.to_vec()));
        Ok(())
    }

    fn expire(&mut self, now: u64) {
        while self.0.front().is_some_and(|(end, _)| *end <= now) {
            self.0.pop_front();
        }
    }

    /// How many packets the next frame takes, and its length without its header.
    fn next(&self, aggregate: bool) -> (usize, usize) {
        let most = if aggregate { frame::MAX_PACKETS } else { 1 };
        let (mut count, mut length) = (0, 0);
        for (_, packet) in self.0.iter().take(most) {
            let more = frame::aggregated(packet.len());
            if count > 0 && length + more > MAX_AGGREGATE {
                break;
            }
            count += 1;
            length += more;
        }
        (count, length)
    }

    fn take(&mut self, count: usize) -> Vec<Vec<u8>> {
        self.0.drain(..count).map(|(_, packet)| packet).collect()
    }
}

/// A node of AWDL on a radio. It has no thread and no timer: call [`Link::poll`] when the radio
/// has a frame and at [`Link::wake_at`]. Every time is in microseconds of one clock that never
/// goes back, whatever its start.
pub struct Link<R> {
    radio: R,
    config: Config,
    writer: Writer,
    peers: BTreeMap<MacAddr, Peer>,
    groups: Queue,
    claim: Claim,
    schedule: Schedule,
    /// The node whose schedule is ours already.
    followed: Option<MacAddr>,
    next_periodic: u64,
    /// No master beacon before, however the slots move.
    next_master: u64,
    /// The slot the last one was in.
    master_slot: Option<u32>,
    /// Until when the radio has frames to send.
    busy_until: u64,
    /// Which peer's queue goes first.
    turn: usize,
    refused: u64,
    /// The radio may have more frames.
    unread: bool,
}

impl<R: Radio> Link<R> {
    pub fn new(radio: R, config: Config, now: u64) -> io::Result<Link<R>> {
        let named = (1..=63).contains(&config.name.len());
        let channel = [6, 44, 149].contains(&config.channel);
        if config.address.is_group() || !named || !channel || config.slots == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Link {
            radio,
            writer: Writer::new(config.address),
            peers: BTreeMap::new(),
            groups: Queue::default(),
            claim: Claim::own(config.address, config.metric),
            schedule: Schedule::default(),
            followed: None,
            next_periodic: now,
            next_master: now,
            master_slot: None,
            busy_until: now,
            turn: 0,
            refused: 0,
            unread: false,
            config,
        })
    }

    /// The master of the schedule: ourselves when no peer has a better one.
    pub fn master(&self) -> MacAddr {
        self.claim.master
    }

    pub fn peers(&self) -> Vec<MacAddr> {
        let joined = self.peers.iter().filter(|(_, p)| p.joined());
        joined.map(|(&address, _)| address).collect()
    }

    /// The malformed frames heard so far.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    /// The place in the schedule at this time, in microseconds: each slot is 2^16 of them, and
    /// slot 0 begins at every multiple of 2^20.
    pub fn schedule(&self, now: u64) -> u64 {
        self.schedule.at(now).microseconds().into()
    }

    /// Queues an IPv6 packet, to a peer's link-local address or to a multicast one. It goes in
    /// the next slot that we share with the peer, once, and is given up after 2 s. One to a
    /// group goes when as many peers as possible are there, which may not be all of them.
    pub fn send(&mut self, now: u64, packet: &[u8]) -> Result<(), SendError> {
        let to = packet.get(24..).and_then(|p| p.first_chunk());
        let (Some(to), true) = (to, frame::ipv6_length(packet) == Some(packet.len())) else {
            return Err(SendError::NotAPacket);
        };
        if packet.len() > MAX_PACKET {
            return Err(SendError::NotAPacket);
        }
        let to = MacAddr::of_ipv6(to).ok_or(SendError::NoPeer)?;
        if to.0[..2] == [0x33, 0x33] {
            return self.groups.push(now, packet);
        }
        let peer = self.peers.get_mut(&to).filter(|p| p.joined());
        peer.ok_or(SendError::NoPeer)?.queue.push(now, packet)
    }

    /// Reads what the radio heard, and sends what is due.
    pub fn poll(&mut self, now: u64) -> io::Result<Vec<Event>> {
        let mut events = Vec::new();
        self.unread = true;
        for _ in 0..MAX_FRAMES {
            let Some((at, frame)) = self.radio.receive()? else {
                self.unread = false;
                break;
            };
            if self.hear(at.min(now), &frame, &mut events).is_err() {
                self.refused = self.refused.saturating_add(1);
            }
        }
        self.drop_silent(now, &mut events);
        self.send_beacons(now)?;
        self.send_packets(now)?;
        Ok(events)
    }

    /// When to call [`Link::poll`] next, if the radio hears nothing before.
    pub fn wake_at(&self, now: u64) -> u64 {
        if self.unread {
            return now;
        }
        let master = self.next_master.max(now + self.until_master_beacon(now));
        let silent = self.peers.values().map(|p| p.heard + PEER_LIFE);
        let packets = self.queues().filter_map(|(slots, queue)| {
            let (count, length) = queue.next(self.config.aggregate);
            if count == 0 {
                return None;
            }
            let wait = self.until_packet(now, slots, length)?;
            // The radio takes more when half of what it has is sent.
            let room = self.busy_until.saturating_sub(AHEAD / 2);
            Some(room.max(now + wait))
        });
        let times = [self.next_periodic, master].into_iter();
        let next = times.chain(silent).chain(packets).min();
        next.unwrap_or(now).max(now)
    }

    fn hear(&mut self, at: u64, frame: &[u8], events: &mut Vec<Event>) -> Result<(), Malformed> {
        match frame::read(frame)? {
            Some(Frame::Beacon { from, kind, fields }) if from != self.config.address => {
                let beacon = Beacon::read(fields)?;
                self.hear_beacon(at, from, kind, beacon, events);
            }
            Some(Frame::Data { from, packets }) => {
                let Some(peer) = self.peers.get_mut(&from).filter(|p| p.joined()) else {
                    return Ok(());
                };
                // In the middle of a transfer, its beacons may not be heard for seconds.
                peer.heard = at;
                for packet in packets {
                    if packet.to == self.config.address || packet.to.is_group() {
                        let packet = packet.data.to_vec();
                        events.push(Event::Packet { from, packet });
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn hear_beacon(
        &mut self,
        at: u64,
        from: MacAddr,
        kind: Kind,
        beacon: Beacon,
        events: &mut Vec<Event>,
    ) {
        if !self.peers.contains_key(&from) && self.peers.len() == MAX_PEERS {
            return;
        }
        let peer = self.peers.entry(from).or_insert(Peer {
            heard: at,
            announced: false,
            versioned: false,
            claim: None,
            slots: 0,
            queue: Queue::default(),
        });
        let before = peer.joined();
        peer.heard = at;
        peer.announced |= kind == Kind::Master;
        peer.versioned |= beacon.versioned;
        peer.claim = beacon.claim.or(peer.claim);
        if let Some(channels) = beacon.channels {
            let ours = |&slot: &usize| channels[slot] == self.config.channel;
            let slots = (0..channels.len()).filter(ours);
            peer.slots = slots.fold(0, |slots, slot| slots | 1 << slot);
        }
        if peer.joined() && !before {
            events.push(Event::PeerJoined(from));
        }
        self.elect();
        if let (true, Some(place)) = (self.claim.sync == from, beacon.place) {
            let first = self.followed != Some(from);
            self.schedule.follow(at, place, first);
            self.followed = Some(from);
        }
    }

    fn elect(&mut self) {
        let own = Claim::own(self.config.address, self.config.metric);
        let joined = self.peers.iter().filter(|(_, p)| p.joined());
        self.claim = elect(own, joined.filter_map(|(&a, p)| Some((a, p.claim?))));
        // Without a master, the schedule goes on as it was.
        if self.followed != Some(self.claim.sync) {
            self.followed = None;
        }
    }

    fn drop_silent(&mut self, now: u64, events: &mut Vec<Event>) {
        let count = self.peers.len();
        self.peers.retain(|&address, peer| {
            let here = now.saturating_sub(peer.heard) < PEER_LIFE;
            if !here && peer.joined() {
                events.push(Event::PeerLeft(address));
            }
            here
        });
        if self.peers.len() != count {
            self.elect();
        }
    }

    fn send_beacons(&mut self, now: u64) -> io::Result<()> {
        if now >= self.next_periodic {
            self.next_periodic = now + u64::from(PERIOD) * TU;
            self.send_beacon(now, Kind::Periodic)?;
        }
        if now >= self.next_master && self.until_master_beacon(now) == 0 {
            self.next_master = now + u64::from(SLOT / 2);
            self.master_slot = Some(self.schedule.at(now).slot_count());
            self.send_beacon(now, Kind::Master)?;
        }
        Ok(())
    }

    fn send_beacon(&mut self, now: u64, kind: Kind) -> io::Result<()> {
        // It leaves after the packets the radio still has, and says where the schedule is then.
        let start = now.max(self.busy_until);
        let own = Own {
            address: self.config.address,
            name: &self.config.name,
            channel: self.config.channel,
            slots: self.config.slots,
            metric: self.config.metric,
            claim: self.claim,
            place: self.schedule.at(start),
        };
        let frame = self.writer.beacon(kind, start, &own.write(kind));
        self.busy_until = start + u64::from(air_time(frame.len()));
        self.radio.send(&frame)
    }

    /// A master beacon goes once in each slot we serve, from the middle of it on.
    fn until_master_beacon(&self, now: u64) -> u64 {
        let place = self.schedule.at(now);
        let slots = self.config.slots;
        let sent = self.master_slot == Some(place.slot_count());
        if serves(slots, place.slot()) && !sent {
            return (SLOT / 2).saturating_sub(place.into_slot()).into();
        }
        let served = (1..=SLOTS).find(|n| serves(slots, place.slot() + n));
        (served.unwrap_or(SLOTS) * SLOT + SLOT / 2 - place.into_slot()).into()
    }

    /// The slots in which most peers are there with us.
    fn group_slots(&self) -> Slots {
        let joined = || self.peers.values().filter(|p| p.joined());
        let there = |slot| {
            let ours = serves(self.config.slots, slot);
            joined().filter(|p| ours && serves(p.slots, slot)).count()
        };
        let most = (0..SLOTS).map(there).max().unwrap_or(0);
        (0..SLOTS)
            .filter(|&slot| most > 0 && there(slot) == most)
            .fold(0, |slots, slot| slots | 1 << slot)
    }

    /// Each queue, with the slots it may go in.
    fn queues(&self) -> impl Iterator<Item = (Slots, &Queue)> {
        let peers = self.peers.values();
        let peers = peers.map(|p| (p.slots & self.config.slots, &p.queue));
        let groups = (!self.groups.0.is_empty()).then(|| (self.group_slots(), &self.groups));
        groups.into_iter().chain(peers)
    }

    /// How long before a packet can go, from the moment the radio is free. `None` when it never
    /// can.
    fn until_packet(&self, now: u64, slots: Slots, length: usize) -> Option<u64> {
        let place = self.schedule.at(now.max(self.busy_until));
        schedule::wait(slots, place, air_time(length), GUARD).map(u64::from)
    }

    fn send_packets(&mut self, now: u64) -> io::Result<()> {
        self.groups.expire(now);
        for peer in self.peers.values_mut() {
            peer.queue.expire(now);
        }
        let group_slots = self.group_slots();
        while self.send_frame(now, None, group_slots)? {}
        // One frame for each peer in turn, until none can go.
        let peers: Vec<(MacAddr, Slots)> = self
            .peers
            .iter()
            .filter(|(_, p)| !p.queue.0.is_empty())
            .map(|(&address, p)| (address, p.slots & self.config.slots))
            .collect();
        let mut stopped = 0;
        while stopped < peers.len() {
            self.turn = (self.turn + 1) % peers.len();
            let (to, slots) = peers[self.turn];
            stopped = match self.send_frame(now, Some(to), slots)? {
                true => 0,
                false => stopped + 1,
            };
        }
        Ok(())
    }

    /// Sends the next frame to this peer, or to a group, if it can go now.
    fn send_frame(&mut self, now: u64, peer: Option<MacAddr>, slots: Slots) -> io::Result<bool> {
        let start = now.max(self.busy_until);
        let queue = match peer {
            Some(address) => self.peers.get(&address).map(|p| &p.queue),
            None => Some(&self.groups),
        };
        let aggregate = self.config.aggregate && peer.is_some();
        let (count, length) = queue.map_or((0, 0), |q| q.next(aggregate));
        if count == 0 || start >= now + AHEAD || self.until_packet(now, slots, length) != Some(0) {
            return Ok(false);
        }
        let queue = match peer {
            Some(address) => self.peers.get_mut(&address).map(|p| &mut p.queue),
            None => Some(&mut self.groups),
        };
        let packets = queue.map_or(Vec::new(), |q| q.take(count));
        let destination = packets[0][24..].first_chunk().and_then(MacAddr::of_ipv6);
        let Some(to) = peer.or(destination) else {
            return Ok(true);
        };
        self.busy_until = start + u64::from(air_time(length));
        let frame = self.writer.data(to, &packets);
        self.radio.send(&frame)?;
        Ok(true)
    }
}
