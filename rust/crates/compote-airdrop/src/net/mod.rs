//! IPv6, TCP and mDNS over the link of [`awdl`](crate::awdl), inside the program: no network
//! interface, no socket and no right of the system is needed.
//!
//! [`Network`] is the side of the radio: its caller polls it, as it would a [`Link`]. [`Handle`]
//! is the side of the transfers: it opens and takes connections, which are streams for a
//! [`Sender`](crate::Sender) or a [`Receiver`](crate::Receiver), and [`Finder`] looks for the
//! receivers near.
//!
//! Whatever comes from the air is hostile. A packet counts only if its source is the address of
//! the node that sent it, but nothing proves that a node is who it says: one can take the MAC
//! address of another, and TLS alone protects what a connection carries. Only TCP and AirDrop's
//! mDNS are read, everything else is dropped without an answer. There are never more than 16
//! connections from others, 4 of them from one node, 16 to others, and one service known for
//! each peer of the link.

mod find;
mod mdns;
mod recovery;
mod stream;

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use smoltcp::{
    iface::{Config as InterfaceConfig, Interface, SocketHandle, SocketSet},
    phy::{self, DeviceCapabilities, Medium},
    socket::tcp::{Socket, SocketBuffer, State as Tcp},
    time::{Duration, Instant},
    wire::{HardwareAddress, IpProtocol, Ipv6Packet, TcpPacket, UdpPacket},
};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::awdl::{Config, Event, Link, MacAddr, Radio};
use mdns::{Repeat, Service};
use recovery::Recovery;

pub use find::{Finder, Found};
pub use stream::{Listener, Stream};

/// Where AirDrop's receivers listen, unless their mDNS records say otherwise.
pub const PORT: u16 = 8770;

const MTU: usize = 1500;
/// More than the link's queue for a peer would lose packets: this is 46 of its 64.
const SEND_BUFFER: usize = 64 << 10;
const RECEIVE_BUFFER: usize = 256 << 10;

/// Connections from others, open or not yet.
const MAX_TAKEN: usize = 16;
const MAX_TAKEN_PER_PEER: usize = 4;
const MAX_OPENED: usize = 16;
/// Connections that the program has left and that are not closed yet.
const MAX_LEFT: usize = 16;
/// Sockets that wait for a connection.
const BACKLOG: usize = 4;

/// For the other end of a new connection to confirm it.
const CONFIRM: u64 = 5_000_000;
/// For a connection that the program has left to be closed by both ends.
const LEAVE: u64 = 10_000_000;
/// A connection is lost when nothing was heard on it for this long, although it was asked for a
/// sign of life every [`KEEP_ALIVE`].
const SILENCE: Duration = Duration::from_secs(20);
const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// What runs over a link. It has no thread and no timer: call [`Network::poll`] when the radio
/// has a frame, at [`Network::wake_at`], and when [`Network::changed`] returns. The times are
/// those of [`Link`].
///
/// Dropping it ends every connection.
pub struct Network<R> {
    link: Link<R>,
    start: u64,
    /// Heard while the link was sending.
    heard: Vec<Event>,
    shared: Arc<Shared>,
}

/// Opens and takes connections on a [`Network`], from any task.
#[derive(Clone)]
pub struct Handle(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    /// The program did something that [`Network::poll`] has to carry out.
    work: Notify,
    /// A peer, a service or a connection to take came or went.
    news: Notify,
}

struct State {
    address: MacAddr,
    id: String,
    interface: Interface,
    sockets: SocketSet<'static>,
    connections: Vec<Connection>,
    recovery: Recovery,
    next_port: u16,
    peers: BTreeMap<MacAddr, Service>,
    /// The port of the [`Listener`].
    listening: Option<u16>,
    /// The last one that was announced.
    announced_port: u16,
    /// How many [`Finder`]s there are.
    finders: usize,
    announce: Repeat,
    query: Repeat,
    /// The goodbye of a service that is no more, and how often it is still to be said.
    goodbye: Option<(Vec<u8>, Repeat)>,
    is_over: bool,
    has_news: bool,
}

struct Connection {
    handle: SocketHandle,
    /// Nobody yet when it waits for one.
    peer: Option<MacAddr>,
    taken: bool,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Waiting,
    Unconfirmed {
        until: u64,
    },
    /// Open, and not yet taken by [`Listener::accept`].
    Ready,
    /// The program has a [`Stream`] of it.
    Held,
    /// It has none any more.
    Left {
        until: Option<u64>,
    },
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `check` has something to return.
    async fn when<T>(&self, mut check: impl FnMut(&mut State) -> Option<T>) -> T {
        loop {
            let mut news = std::pin::pin!(self.news.notified());
            news.as_mut().enable();
            if let Some(found) = check(&mut self.state()) {
                return found;
            }
            news.await;
        }
    }
}

impl<R: Radio> Network<R> {
    /// The name in `config` is not used: the node is called by its [`Handle::id`].
    pub fn new(radio: R, mut config: Config, now: u64) -> io::Result<Network<R>> {
        let id = service_id();
        config.name = id.clone();
        let address = config.address;
        let mut link = Link::new(radio, config, now)?;
        let mut options = InterfaceConfig::new(HardwareAddress::Ip);
        // What the first sequence number of a connection comes from.
        options.random_seed = Uuid::new_v4().as_u64_pair().0;
        let mut device = Device {
            link: &mut link,
            recovery: &mut Recovery::default(),
            now,
            packet: None,
        };
        let mut interface = Interface::new(options, &mut device, Instant::ZERO);
        interface.update_ip_addrs(|addresses| {
            // There is room for two.
            let _ = addresses.push(smoltcp::wire::IpCidr::new(address.link_local().into(), 64));
        });
        let state = State {
            address,
            id,
            interface,
            sockets: SocketSet::new(Vec::new()),
            connections: Vec::new(),
            recovery: Recovery::default(),
            next_port: Uuid::new_v4().as_u64_pair().0 as u16,
            peers: BTreeMap::new(),
            listening: None,
            announced_port: 0,
            finders: 0,
            announce: Repeat::default(),
            query: Repeat::default(),
            goodbye: None,
            is_over: false,
            has_news: false,
        };
        Ok(Network {
            link,
            start: now,
            heard: Vec::new(),
            shared: Arc::new(Shared {
                state: Mutex::new(state),
                work: Notify::new(),
                news: Notify::new(),
            }),
        })
    }

    pub fn handle(&self) -> Handle {
        Handle(self.shared.clone())
    }

    pub fn link(&self) -> &Link<R> {
        &self.link
    }

    /// Returns when [`Network::poll`] is to be called because of what the program did.
    pub async fn changed(&self) {
        self.shared.work.notified().await;
    }

    /// Reads what the radio heard, and sends what is due.
    pub fn poll(&mut self, now: u64) -> io::Result<()> {
        let mut events = std::mem::take(&mut self.heard);
        events.extend(self.link.poll(now)?);
        let shared = self.shared.clone();
        let mut state = shared.state();
        let time = self.time(now);
        for event in events {
            match event {
                Event::PeerJoined(peer) => state.joined(peer, now),
                Event::PeerLeft(peer) => {
                    state.peers.remove(&peer);
                    state.has_news = true;
                }
                Event::Packet { from, packet } => self.hear(&mut state, now, from, packet),
            }
        }
        let State {
            interface,
            sockets,
            recovery,
            ..
        } = &mut *state;
        let mut device = Device {
            link: &mut self.link,
            recovery,
            now,
            packet: None,
        };
        interface.poll(time, &mut device, sockets);
        state.tidy(now);
        for packet in state.recovery.due(now) {
            let _ = self.link.send(now, &packet);
        }
        for message in state.messages(now) {
            let packet = mdns::packet(state.address, &message);
            // Lost if there is no room, as it could be on the air: it is said again.
            let _ = self.link.send(now, &packet);
        }
        if std::mem::take(&mut state.has_news) {
            shared.news.notify_waiters();
        }
        drop(state);
        // What was queued goes now if it can.
        self.heard = self.link.poll(now)?;
        Ok(())
    }

    /// When to call [`Network::poll`] next, if nothing happens before.
    pub fn wake_at(&self, now: u64) -> u64 {
        if !self.heard.is_empty() {
            return now;
        }
        let mut state = self.shared.state();
        let State {
            interface, sockets, ..
        } = &mut *state;
        let tcp = interface.poll_delay(self.time(now), sockets);
        let tcp = tcp.map(|delay| now + delay.total_micros());
        let times = [tcp, state.next_deadline()].into_iter().flatten();
        let link = self.link.wake_at(now);
        times.fold(link, u64::min).max(now)
    }

    fn time(&self, now: u64) -> Instant {
        Instant::from_micros(now.saturating_sub(self.start) as i64)
    }

    fn hear(&mut self, state: &mut State, now: u64, from: MacAddr, packet: Vec<u8>) {
        let Ok(ip) = Ipv6Packet::new_checked(&packet[..]) else {
            return;
        };
        if ip.src_addr() != from.link_local() {
            return;
        }
        let is_ours = ip.dst_addr() == state.address.link_local();
        match ip.next_header() {
            IpProtocol::Tcp if is_ours => {
                if !state.admits(from, ip.payload()) {
                    return;
                }
                let time = self.time(now);
                for packet in state.recovery.heard(now, &packet) {
                    let _ = self.link.send(now, &packet);
                }
                let State {
                    interface,
                    sockets,
                    recovery,
                    ..
                } = state;
                let mut device = Device {
                    link: &mut self.link,
                    recovery,
                    now,
                    packet: Some(packet),
                };
                interface.poll_ingress_single(time, &mut device, sockets);
                // Another socket is to wait before the next packet.
                state.tidy(now);
            }
            IpProtocol::Udp if is_ours || ip.dst_addr() == mdns::GROUP => {
                let (source, to) = (ip.src_addr().into(), ip.dst_addr().into());
                let Ok(udp) = UdpPacket::new_checked(ip.payload()) else {
                    return;
                };
                let ports = [udp.src_port(), udp.dst_port()];
                if ports == [mdns::PORT; 2] && udp.verify_checksum(&source, &to) {
                    state.hear_mdns(now, from, udp.payload());
                }
            }
            _ => {}
        }
    }
}

impl<R> Drop for Network<R> {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.is_over = true;
        for (_, socket) in state.sockets.iter_mut() {
            let smoltcp::socket::Socket::Tcp(socket) = socket;
            socket.abort();
        }
        drop(state);
        self.shared.news.notify_waiters();
    }
}

impl State {
    fn socket(&mut self, handle: SocketHandle) -> &mut Socket<'static> {
        self.sockets.get_mut(handle)
    }

    fn joined(&mut self, peer: MacAddr, now: u64) {
        self.peers.insert(peer, Service::default());
        self.announce.restart(now);
        self.query.restart(now);
        self.has_news = true;
    }

    fn add_socket(&mut self) -> SocketHandle {
        let buffer = |size| SocketBuffer::new(vec![0; size]);
        let mut socket = Socket::new(buffer(RECEIVE_BUFFER), buffer(SEND_BUFFER));
        socket.set_timeout(Some(SILENCE));
        socket.set_keep_alive(Some(KEEP_ALIVE));
        // Messages are written whole, and the next is not written before the answer.
        socket.set_nagle_enabled(false);
        self.sockets.add(socket)
    }

    fn taken(&self) -> impl Iterator<Item = &Connection> {
        let counts =
            |c: &&Connection| c.taken && !matches!(c.stage, Stage::Waiting | Stage::Left { .. });
        self.connections.iter().filter(counts)
    }

    /// Whether TCP is to see this segment: one that would open a connection too many is lost,
    /// so that its sender tries again, where TCP would refuse it.
    fn admits(&self, from: MacAddr, segment: &[u8]) -> bool {
        let Ok(tcp) = TcpPacket::new_checked(segment) else {
            return false;
        };
        let listens = self.listening == Some(tcp.dst_port());
        if !tcp.syn() || tcp.ack() || !listens {
            return true;
        }
        let again = self.connections.iter().any(|c| {
            let socket: &Socket = self.sockets.get(c.handle);
            let remote = socket.remote_endpoint();
            c.peer == Some(from) && remote.is_some_and(|r| r.port == tcp.src_port())
        });
        let room = self.connections.iter().any(|c| c.stage == Stage::Waiting);
        let of_peer = self.taken().filter(|c| c.peer == Some(from)).count();
        again || (room && of_peer < MAX_TAKEN_PER_PEER)
    }

    /// Moves the connections to the stage they are in, forgets those that are over, and has as
    /// many sockets wait as there is room for.
    fn tidy(&mut self, now: u64) {
        let mut connections = std::mem::take(&mut self.connections);
        connections.retain_mut(|c| {
            let socket: &mut Socket = self.sockets.get_mut(c.handle);
            let state = socket.state();
            if c.stage == Stage::Waiting && state != Tcp::Listen {
                c.peer = socket.remote_endpoint().and_then(|r| {
                    let smoltcp::wire::IpAddress::Ipv6(address) = r.addr;
                    MacAddr::of_ipv6(&address.octets())
                });
                let until = now + CONFIRM;
                c.stage = Stage::Unconfirmed { until };
            }
            let stays = match &mut c.stage {
                Stage::Unconfirmed { until } => match state {
                    // Its other end took it back.
                    Tcp::Listen | Tcp::Closed => false,
                    Tcp::SynReceived => now < *until,
                    _ => {
                        c.stage = Stage::Ready;
                        self.has_news = true;
                        true
                    }
                },
                Stage::Ready => state != Tcp::Closed,
                Stage::Left { until } => {
                    let until = *until.get_or_insert(now + LEAVE);
                    // Nobody reads what still comes.
                    while socket.can_recv() {
                        let _ = socket.recv(|data| (data.len(), ()));
                    }
                    if now >= until {
                        socket.abort();
                    }
                    // Once it is closed, there may be a reset to send.
                    state != Tcp::Closed || socket.remote_endpoint().is_some()
                }
                Stage::Waiting | Stage::Held => true,
            };
            if !stays {
                self.sockets.remove(c.handle);
            }
            stays
        });
        self.connections = connections;
        self.recovery.keep(|key| {
            self.connections.iter().any(|c| {
                let socket: &Socket = self.sockets.get(c.handle);
                let ends = socket.local_endpoint().zip(socket.remote_endpoint());
                let ports = ends.map(|(local, remote)| (local.port, remote.port));
                let is_its = c.peer == Some(key.peer) && ports == Some((key.local, key.remote));
                is_its && socket.state() != Tcp::Closed
            })
        });
        let is_left = |c: &Connection| matches!(c.stage, Stage::Left { .. });
        let mut left = self.connections.iter().filter(|c| is_left(c)).count();
        while left > MAX_LEFT
            && let Some(oldest) = self.connections.iter().position(is_left)
        {
            let oldest = self.connections.remove(oldest);
            self.sockets.remove(oldest.handle);
            left -= 1;
        }
        if let Some(port) = self.listening {
            let waiting = |c: &&Connection| c.stage == Stage::Waiting;
            let waiting = self.connections.iter().filter(waiting).count();
            let wanted = BACKLOG.min(MAX_TAKEN - self.taken().count().min(MAX_TAKEN));
            for _ in waiting..wanted {
                let handle = self.add_socket();
                // It fails for port 0 only, and a listener has another.
                let _ = self.socket(handle).listen(port);
                self.connections.push(Connection {
                    handle,
                    peer: None,
                    taken: true,
                    stage: Stage::Waiting,
                });
            }
        }
    }

    fn next_deadline(&self) -> Option<u64> {
        let connections = self.connections.iter().filter_map(|c| match c.stage {
            Stage::Unconfirmed { until } => Some(until),
            Stage::Left { until } => Some(until.unwrap_or(0)),
            _ => None,
        });
        let others = [self.next_message(), self.recovery.next()];
        connections.chain(others.into_iter().flatten()).min()
    }
}

/// The link, as TCP sees it.
struct Device<'a, R> {
    link: &'a mut Link<R>,
    recovery: &'a mut Recovery,
    now: u64,
    /// The one that was heard.
    packet: Option<Vec<u8>>,
}

struct Incoming(Vec<u8>);

struct Outgoing<'a, R> {
    link: &'a mut Link<R>,
    recovery: &'a mut Recovery,
    now: u64,
}

impl<R: Radio> phy::Device for Device<'_, R> {
    type RxToken<'a>
        = Incoming
    where
        Self: 'a;
    type TxToken<'a>
        = Outgoing<'a, R>
    where
        Self: 'a;

    fn receive(&mut self, now: Instant) -> Option<(Incoming, Outgoing<'_, R>)> {
        let packet = self.packet.take()?;
        Some((Incoming(packet), self.transmit(now)?))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_, R>> {
        Some(Outgoing {
            link: self.link,
            recovery: self.recovery,
            now: self.now,
        })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ip;
        capabilities.max_transmission_unit = MTU;
        capabilities
    }
}

impl phy::RxToken for Incoming {
    fn consume<T, F: FnOnce(&[u8]) -> T>(self, read: F) -> T {
        read(&self.0)
    }
}

impl<R: Radio> phy::TxToken for Outgoing<'_, R> {
    fn consume<T, F: FnOnce(&mut [u8]) -> T>(self, length: usize, write: F) -> T {
        let mut packet = vec![0; length];
        let result = write(&mut packet);
        self.recovery.sent(self.now, &packet);
        // To a node that left, or too many at once: TCP sends it again.
        let _ = self.link.send(self.now, &packet);
        result
    }
}

/// Twelve hexadecimal digits, by chance.
fn service_id() -> String {
    let bytes = Uuid::new_v4().into_bytes();
    bytes[..6].iter().map(|b| format!("{b:02x}")).collect()
}
