//! A simulated air: stations with clocks of their own, and frames that arrive late, or never.
//! Everything comes from a seed, and no test waits for real time.
//!
//! What it leaves out of a real one: collisions, acknowledgements and retries, rates, signal
//! strength, a card that takes milliseconds to change channel, and everything Apple's own
//! implementation does.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::{cell::RefCell, collections::VecDeque, io, rc::Rc};

use compote_airdrop::awdl::{Config, Event, Link, MacAddr, Radio, SendError};

pub const TU: u64 = 1024;
pub const SECOND: u64 = 1_000_000;

/// SplitMix64.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A frame, and when it was heard.
type Heard = (u64, Vec<u8>);

/// A radio whose frames the test carries.
#[derive(Default, Clone)]
pub struct Wire {
    pub heard: Rc<RefCell<VecDeque<Heard>>>,
    pub sent: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl Radio for Wire {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        self.sent.borrow_mut().push(frame.to_vec());
        Ok(())
    }

    fn receive(&mut self) -> io::Result<Option<Heard>> {
        Ok(self.heard.borrow_mut().pop_front())
    }
}

/// What a clock `ppm` parts per million fast counts in that time.
fn drifted(time: u64, ppm: i64) -> u64 {
    let drift = i128::from(time) * i128::from(ppm) / 1_000_000;
    (i128::from(time) + drift) as u64
}

/// What a station runs.
pub trait Node {
    type Event;
    fn poll(&mut self, now: u64) -> io::Result<Vec<Self::Event>>;
    fn wake_at(&self, now: u64) -> u64;
    /// Whether its program did something since it was last asked.
    fn stirred(&self) -> bool {
        false
    }
}

impl Node for Link<Wire> {
    type Event = Event;

    fn poll(&mut self, now: u64) -> io::Result<Vec<Event>> {
        Link::poll(self, now)
    }

    fn wake_at(&self, now: u64) -> u64 {
        Link::wake_at(self, now)
    }
}

pub struct Station<N: Node> {
    pub link: N,
    wire: Wire,
    /// Its clock at the start, and how fast it runs, in parts per million.
    clock: u64,
    ppm: i64,
    wake: u64,
    /// Until when its radio is sending what it was given.
    busy: u64,
    pub on: bool,
    /// With the true time of each.
    pub events: Vec<(u64, N::Event)>,
}

impl<N: Node> Station<N> {
    fn local(&self, now: u64) -> u64 {
        self.clock + drifted(now, self.ppm)
    }

    /// The first true time at which its clock shows `local`.
    fn real(&self, local: u64) -> u64 {
        let elapsed = i128::from(local.saturating_sub(self.clock));
        let mut now = (elapsed * 1_000_000 / i128::from(1_000_000 + self.ppm)) as u64;
        while self.local(now) < local {
            now += 1;
        }
        now
    }
}

pub struct Sent {
    /// When it began and ended on the air: after what the same radio was given before it.
    pub at: u64,
    pub until: u64,
    pub by: usize,
    pub frame: Vec<u8>,
}

pub struct Air<N: Node = Link<Wire>> {
    pub now: u64,
    pub stations: Vec<Station<N>>,
    /// Everything that was sent, lost or not.
    pub log: Vec<Sent>,
    /// Percent of the frames that each receiver misses.
    pub loss: u64,
    /// The most a frame takes to be heard, in microseconds.
    pub delay: u64,
    /// Pairs that are too far apart to hear each other.
    pub apart: Vec<(usize, usize)>,
    /// Frames that nobody hears.
    pub lost: fn(&[u8]) -> bool,
    /// Whether to keep `log`.
    pub logs: bool,
    random: Random,
    flying: Vec<(u64, usize, Vec<u8>)>,
}

impl Air {
    pub fn new(seed: u64) -> Air {
        Air::of(seed)
    }

    /// A station that starts now, with a clock `ppm` fast.
    pub fn join(&mut self, config: Config, ppm: i64) -> usize {
        self.add(ppm, |wire, now| Link::new(wire, config, now).unwrap())
    }

    pub fn send(&mut self, from: usize, packet: &[u8]) -> Result<(), SendError> {
        self.with(from, |link, now| link.send(now, packet))
    }

    pub fn masters(&self) -> Vec<MacAddr> {
        let on = self.stations.iter().filter(|s| s.on);
        on.map(|s| s.link.master()).collect()
    }
}

impl<N: Node> Air<N> {
    pub fn of(seed: u64) -> Air<N> {
        Air {
            now: 0,
            stations: Vec::new(),
            log: Vec::new(),
            loss: 0,
            delay: 200,
            apart: Vec::new(),
            lost: |_| false,
            logs: true,
            random: Random(seed),
            flying: Vec::new(),
        }
    }

    /// A station that starts now, with a clock `ppm` fast.
    pub fn add(&mut self, ppm: i64, make: impl FnOnce(Wire, u64) -> N) -> usize {
        let wire = Wire::default();
        // Not zero: nobody's clocks start together.
        let clock = self.random.below(1 << 40);
        let local = clock + drifted(self.now, ppm);
        let station = Station {
            link: make(wire.clone(), local),
            wire,
            clock,
            ppm,
            wake: self.now,
            busy: 0,
            on: true,
            events: Vec::new(),
        };
        self.stations.push(station);
        self.stations.len() - 1
    }

    /// Has a station do something now.
    pub fn with<T>(&mut self, station: usize, work: impl FnOnce(&mut N, u64) -> T) -> T {
        let now = self.now;
        let station = &mut self.stations[station];
        let local = station.local(now);
        station.wake = now;
        work(&mut station.link, local)
    }

    /// Puts a frame on the air that no station sent.
    pub fn inject(&mut self, frame: &[u8]) {
        self.fly(usize::MAX, self.now, frame);
    }

    fn fly(&mut self, by: usize, from: u64, frame: &[u8]) {
        if (self.lost)(frame) {
            return;
        }
        for to in 0..self.stations.len() {
            let far = self.apart.contains(&(by, to)) || self.apart.contains(&(to, by));
            if to != by && !far && self.random.below(100) >= self.loss {
                let at = from + 1 + self.random.below(self.delay + 1);
                self.flying.push((at, to, frame.to_vec()));
            }
        }
    }

    pub fn run_for(&mut self, time: u64) {
        let end = self.now + time;
        for station in self.stations.iter_mut().filter(|s| s.on) {
            if station.link.stirred() {
                station.wake = self.now;
            }
        }
        loop {
            let wakes = self.stations.iter().filter(|s| s.on).map(|s| s.wake);
            let next = wakes.chain(self.flying.iter().map(|f| f.0)).min();
            let Some(next) = next.filter(|&t| t < end) else {
                self.now = end;
                self.log.sort_by_key(|s| s.at);
                return;
            };
            self.now = self.now.max(next);
            let now = self.now;
            let (landed, flying) = std::mem::take(&mut self.flying)
                .into_iter()
                .partition(|f| f.0 <= now);
            self.flying = flying;
            for (_, to, frame) in landed {
                let station = &mut self.stations[to];
                let local = station.local(now);
                station.wire.heard.borrow_mut().push_back((local, frame));
                station.wake = now;
            }
            for by in 0..self.stations.len() {
                let station = &mut self.stations[by];
                if !station.on || station.wake > now {
                    station.wire.heard.borrow_mut().retain(|_| station.on);
                    continue;
                }
                let local = station.local(now);
                let events = station.link.poll(local).unwrap();
                station.events.extend(events.into_iter().map(|e| (now, e)));
                let wake = station.link.wake_at(local);
                station.wake = station.real(wake).max(now + 1);
                let sent = std::mem::take(&mut *station.wire.sent.borrow_mut());
                for frame in sent {
                    // 24 Mb/s, and 100 us around each frame.
                    let at = self.stations[by].busy.max(now);
                    let until = at + 100 + frame.len() as u64 * 8 / 24;
                    self.stations[by].busy = until;
                    self.fly(by, until, &frame);
                    if self.logs {
                        self.log.push(Sent {
                            at,
                            until,
                            by,
                            frame,
                        });
                    }
                }
            }
        }
    }
}

pub fn mac(n: u8) -> MacAddr {
    MacAddr([0x02, 0, 0, 0, 0, n])
}

/// The link-local address of [`mac`], made by hand: the bit 0x02 of the first byte turned over,
/// and `ff:fe` in the middle.
pub fn address(n: u8) -> [u8; 16] {
    [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0, 0, n]
}

/// An IPv6 packet with no upper layer (next header 59).
pub fn packet(from: u8, to: [u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x60, 0, 0, 0];
    out.extend((data.len() as u16).to_be_bytes());
    out.extend([59, 64]);
    out.extend(address(from));
    out.extend(to);
    out.extend(data);
    out
}

/// What a beacon says of its sender's schedule: how far into the cycle of 16 slots it is, in
/// TU, read at the offsets of the specification and not by the code under test.
pub fn announced(frame: &[u8]) -> Option<u64> {
    let start = [127, 0x00, 0x17, 0xf2, 8, 0x10];
    if frame[0] != 0xd0 || frame[24..30] != start || frame[40] != 4 {
        return None;
    }
    let value = &frame[43..];
    let down = u64::from(u16::from_le_bytes([value[1], value[2]]));
    let window = u64::from(u16::from_le_bytes([value[29], value[30]]));
    Some((window / 4 * 64 + 64 - down) % 1024)
}

pub fn is_data(frame: &[u8]) -> bool {
    frame[0] & 0x0c == 0x08
}
