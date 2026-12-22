//! usbmux version 2, spoken to the device itself: TCP connections to its ports, carried in
//! packets over one pair of USB bulk pipes. This is what usbmuxd does for every other tool;
//! compote does it itself so that it needs no usbmuxd (ADR-4d50, TASK-26e3).
//!
//! Two threads move the packets, so a [`Mux`] outlives any async runtime: compote runs one
//! runtime per step of a command and keeps its connection to the device between them.

use std::{
    collections::{HashMap, VecDeque},
    io,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    task::{Context, Poll, Waker},
    time::Duration,
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::timing;

/// The pair of bulk pipes of the usbmux interface. Both calls block, from two threads.
pub trait Pipes: Send + Sync + 'static {
    /// One transfer from the device; 0 bytes for an empty one.
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize>;
    /// One transfer to the device; an empty one when `data` is empty.
    fn write(&self, data: &[u8]) -> io::Result<()>;
    /// Makes a waiting `read` and every later one fail.
    fn stop(&self);
}

const VERSION: u32 = 0;
const CONTROL: u32 = 1;
const SETUP: u32 = 2;
const TCP: u32 = 6;

const MAGIC: u32 = 0xfeed_face;
/// protocol, length, magic, sent and received packet counts.
const HEADER: usize = 16;
const TCP_HEADER: usize = 20;
/// The largest packet usbmuxd sends.
const MAX_PACKET: usize = 3 * 16384;
const MAX_PAYLOAD: usize = MAX_PACKET - HEADER - TCP_HEADER;
/// A packet longer than this means that the stream is out of step.
const MAX_INCOMING: usize = 1 << 20;
/// A transfer that is a multiple of this must be followed by an empty one: the USB packet
/// size of high-speed bulk pipes, which divides the one of faster links.
const USB_PACKET: usize = 512;
/// What we let the device send before we have read it, per connection.
const WINDOW: usize = 128 << 10;

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;

/// The answer takes milliseconds, or never comes when the device was still changing its USB
/// configuration: the caller then tries again.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(700);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// A running usbmux session with one device.
pub struct Mux {
    state: Arc<Mutex<State>>,
}

struct State {
    /// Packets, with when they were queued if that is timed.
    out: mpsc::Sender<(Vec<u8>, Option<u64>)>,
    /// Packets sent and last packet received, which every header carries.
    sent: u16,
    received: u16,
    next_port: u16,
    connections: HashMap<u16, Connection>,
    /// Why the session ended, once it has.
    dead: Option<(io::ErrorKind, String)>,
}

struct Connection {
    port: u16,
    phase: Phase,
    /// Next byte we send, and the first the device hasn't acknowledged.
    seq: u32,
    acked: u32,
    /// Next byte we expect from the device.
    ack: u32,
    /// How much the device lets us have in flight.
    peer_window: u32,
    /// The window we last advertised.
    advertised: usize,
    incoming: VecDeque<u8>,
    reader: Option<Waker>,
    writer: Option<Waker>,
    connecting: Option<Waker>,
}

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Connecting,
    Open,
    /// The device sent everything it had.
    Ended,
    Reset(String),
}

impl Connection {
    fn wake(&mut self) {
        for waker in [
            self.reader.take(),
            self.writer.take(),
            self.connecting.take(),
        ]
        .into_iter()
        .flatten()
        {
            waker.wake();
        }
    }

    fn in_flight(&self) -> u32 {
        self.seq.wrapping_sub(self.acked)
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl State {
    fn send(&mut self, protocol: u32, payload: &[u8]) {
        let mut packet = Vec::with_capacity(HEADER + payload.len());
        packet.extend(protocol.to_be_bytes());
        packet.extend(((HEADER + payload.len()) as u32).to_be_bytes());
        packet.extend(MAGIC.to_be_bytes());
        packet.extend(self.sent.to_be_bytes());
        packet.extend(self.received.to_be_bytes());
        packet.extend(payload);
        self.sent = self.sent.wrapping_add(1);
        // The writer thread only stops after marking the session dead.
        let _ = self.out.send((packet, timing::stamp()));
    }

    /// Sends a segment of the connection `local`, with our window as it is now.
    fn segment(&mut self, local: u16, flags: u8, data: &[u8]) {
        let Some(c) = self.connections.get_mut(&local) else {
            return;
        };
        let window = WINDOW.saturating_sub(c.incoming.len());
        c.advertised = window;
        let segment = tcp_segment(local, c.port, c.seq, c.ack, flags, window, data);
        let consumed = data.len() as u32 + u32::from(flags & SYN != 0);
        c.seq = c.seq.wrapping_add(consumed);
        self.send(TCP, &segment);
    }

    fn fail(&mut self, error: &io::Error) {
        if self.dead.is_none() {
            self.dead = Some((error.kind(), error.to_string()));
        }
        for connection in self.connections.values_mut() {
            connection.wake();
        }
    }

    fn check(&self) -> io::Result<()> {
        match &self.dead {
            Some((kind, message)) => Err(io::Error::new(
                *kind,
                format!("the USB connection to the device ended: {message}"),
            )),
            None => Ok(()),
        }
    }

    fn receive(&mut self, protocol: u32, counter: u16, payload: &[u8]) {
        self.received = counter;
        match protocol {
            TCP => self.receive_tcp(payload),
            CONTROL => tracing::debug!(
                "usbmux control message: {}",
                String::from_utf8_lossy(payload)
            ),
            other => tracing::debug!("usbmux packet of unknown protocol {other}"),
        }
    }

    fn receive_tcp(&mut self, packet: &[u8]) {
        if packet.len() < TCP_HEADER {
            return;
        }
        let u16_at = |i: usize| u16::from_be_bytes([packet[i], packet[i + 1]]);
        let u32_at =
            |i: usize| u32::from_be_bytes([packet[i], packet[i + 1], packet[i + 2], packet[i + 3]]);
        let (port, local) = (u16_at(0), u16_at(2));
        let (seq, ack, flags) = (u32_at(4), u32_at(8), packet[13]);
        let window = u32::from(u16_at(14)) << 8;
        let offset = (usize::from(packet[12] >> 4) * 4).clamp(TCP_HEADER, packet.len());
        let data = &packet[offset..];

        let Some(c) = self.connections.get_mut(&local).filter(|c| c.port == port) else {
            return;
        };
        if flags & RST != 0 {
            // The device explains itself in the payload, after a type byte.
            let reason = data.get(1..).unwrap_or_default();
            c.phase = Phase::Reset(String::from_utf8_lossy(reason).trim().to_owned());
            c.wake();
            return;
        }
        if flags & ACK != 0 {
            // Ignore an acknowledgement of what we never sent, or older than the last.
            if ack.wrapping_sub(c.acked) <= c.in_flight() {
                c.acked = ack;
            }
            c.peer_window = window;
        }
        if c.phase == Phase::Connecting {
            if flags & (SYN | ACK) == SYN | ACK {
                c.ack = seq.wrapping_add(1);
                c.phase = Phase::Open;
                c.wake();
                self.segment(local, ACK, &[]);
            }
            return;
        }
        let mut answer = false;
        // USB neither loses nor reorders: anything else than the next bytes is a repeat.
        if !data.is_empty() && seq == c.ack {
            c.incoming.extend(data);
            c.ack = c.ack.wrapping_add(data.len() as u32);
            answer = true;
        }
        if flags & FIN != 0 && c.phase == Phase::Open {
            c.ack = c.ack.wrapping_add(1);
            c.phase = Phase::Ended;
            answer = true;
        }
        c.wake();
        if answer {
            self.segment(local, ACK, &[]);
        }
    }
}

fn tcp_segment(
    from: u16,
    to: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: usize,
    data: &[u8],
) -> Vec<u8> {
    let mut segment = Vec::with_capacity(TCP_HEADER + data.len());
    segment.extend(from.to_be_bytes());
    segment.extend(to.to_be_bytes());
    segment.extend(seq.to_be_bytes());
    segment.extend(ack.to_be_bytes());
    segment.push((TCP_HEADER as u8 / 4) << 4);
    segment.push(flags);
    segment.extend(((window >> 8) as u16).to_be_bytes());
    segment.extend([0; 4]); // checksum and urgent pointer, which usbmux leaves empty
    segment.extend(data);
    segment
}

/// Cuts what the device sends, transfer after transfer, into packets.
#[derive(Default)]
struct Packets {
    buffer: Vec<u8>,
}

impl Packets {
    fn push(&mut self, transfer: &[u8]) {
        self.buffer.extend(transfer);
    }

    /// The next whole packet: protocol, counter and payload.
    fn next(&mut self) -> io::Result<Option<(u32, u16, Vec<u8>)>> {
        let bad = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
        if self.buffer.len() < 8 {
            return Ok(None);
        }
        let word = |i: usize| {
            u32::from_be_bytes([
                self.buffer[i],
                self.buffer[i + 1],
                self.buffer[i + 2],
                self.buffer[i + 3],
            ])
        };
        let (protocol, length) = (word(0), word(4) as usize);
        // The version answer has the short header of usbmux 1.
        let header = if protocol == VERSION { 8 } else { HEADER };
        if !(header..=MAX_INCOMING).contains(&length) {
            return Err(bad(format!("usbmux packet of {length} bytes")));
        }
        if self.buffer.len() < length {
            return Ok(None);
        }
        let mut counter = 0;
        if header == HEADER {
            // Ours is feedface; the device answers with its own, faceface.
            let magic = word(8);
            if magic != MAGIC && magic != 0xface_face {
                return Err(bad(format!("usbmux packet with magic {magic:08x}")));
            }
            counter = u16::from_be_bytes([self.buffer[12], self.buffer[13]]);
        }
        let rest = self.buffer.split_off(length);
        let mut packet = std::mem::replace(&mut self.buffer, rest);
        Ok(Some((protocol, counter, packet.split_off(header))))
    }
}

fn write_transfer(pipes: &dyn Pipes, packet: &[u8]) -> io::Result<()> {
    pipes.write(packet)?;
    if packet.len().is_multiple_of(USB_PACKET) {
        pipes.write(&[])?;
    }
    Ok(())
}

impl Mux {
    /// Agrees on version 2 with the device and starts the session. Blocks for the exchange.
    pub fn start(pipes: Arc<dyn Pipes>) -> io::Result<Self> {
        let (out, outgoing) = mpsc::channel();
        let state = Arc::new(Mutex::new(State {
            out,
            sent: 0,
            received: 0xffff,
            next_port: 1,
            connections: HashMap::new(),
            dead: None,
        }));

        let mut hello = Vec::new();
        for word in [VERSION, 20, 2, 0, 0] {
            hello.extend(word.to_be_bytes());
        }
        write_transfer(&*pipes, &hello)?;

        let (ready, version) = mpsc::channel();
        let (reading, reader_pipes) = (state.clone(), pipes.clone());
        std::thread::Builder::new()
            .name("usbmux read".into())
            .spawn(move || {
                let error = read_packets(&*reader_pipes, &reading, &ready);
                lock(&reading).fail(&error);
            })?;
        let Ok(major) = version.recv_timeout(HANDSHAKE_TIMEOUT) else {
            let ended = lock(&state).check();
            // Or this session would take the answers meant for the next one.
            pipes.stop();
            ended?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the device didn't answer on its usbmux interface",
            ));
        };
        if major < 2 {
            pipes.stop();
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("the device speaks usbmux {major}, compote needs version 2"),
            ));
        }

        let writing = state.clone();
        std::thread::Builder::new()
            .name("usbmux write".into())
            .spawn(move || {
                for (packet, queued) in outgoing {
                    if let Err(error) = write_transfer(&*pipes, &packet) {
                        lock(&writing).fail(&error);
                        return;
                    }
                    timing::usb_written(queued);
                }
            })?;
        lock(&state).send(SETUP, &[0x07]);
        Ok(Self { state })
    }

    /// Whether the session still runs: false once the device was unplugged.
    pub fn alive(&self) -> bool {
        lock(&self.state).dead.is_none()
    }

    /// Connects to `port` on the device.
    pub async fn connect(&self, port: u16) -> io::Result<MuxStream> {
        let stream = {
            let mut state = lock(&self.state);
            state.check()?;
            let local = loop {
                let candidate = state.next_port;
                state.next_port = state.next_port.checked_add(1).unwrap_or(1);
                if !state.connections.contains_key(&candidate) {
                    break candidate;
                }
            };
            state.connections.insert(
                local,
                Connection {
                    port,
                    phase: Phase::Connecting,
                    seq: 0,
                    acked: 0,
                    ack: 0,
                    peer_window: 0,
                    advertised: WINDOW,
                    incoming: VecDeque::new(),
                    reader: None,
                    writer: None,
                    connecting: None,
                },
            );
            state.segment(local, SYN, &[]);
            MuxStream {
                state: self.state.clone(),
                local,
            }
        };
        let open = std::future::poll_fn(|cx| {
            let mut state = lock(&self.state);
            if let Err(error) = state.check() {
                return Poll::Ready(Err(error));
            }
            let c = state.connections.get_mut(&stream.local).expect("our own");
            Poll::Ready(match &c.phase {
                Phase::Connecting => {
                    c.connecting = Some(cx.waker().clone());
                    return Poll::Pending;
                }
                Phase::Reset(reason) => Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    format!("the device refused port {port}: {reason}"),
                )),
                Phase::Open | Phase::Ended => Ok(()),
            })
        });
        match tokio::time::timeout(CONNECT_TIMEOUT, open).await {
            Ok(result) => result.map(|()| stream),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("the device didn't answer on port {port}"),
            )),
        }
    }
}

/// Reads packets until the pipe fails, and returns why it did.
fn read_packets(pipes: &dyn Pipes, state: &Mutex<State>, ready: &mpsc::Sender<u32>) -> io::Error {
    let mut transfer = vec![0; 64 << 10];
    let mut packets = Packets::default();
    let mut greeted = false;
    loop {
        match pipes.read(&mut transfer) {
            Ok(length) => packets.push(&transfer[..length]),
            Err(error) => return error,
        }
        loop {
            match packets.next() {
                Ok(None) => break,
                Err(error) => return error,
                Ok(Some((VERSION, _, payload))) => {
                    let major = payload
                        .first_chunk::<4>()
                        .map_or(0, |b| u32::from_be_bytes(*b));
                    greeted = true;
                    let _ = ready.send(major);
                }
                // Left over from whoever spoke to the device before us.
                Ok(Some(_)) if !greeted => {}
                Ok(Some((protocol, counter, payload))) => {
                    lock(state).receive(protocol, counter, &payload);
                }
            }
        }
    }
}

/// A connection to a port of the device. Dropping it closes the connection.
pub struct MuxStream {
    state: Arc<Mutex<State>>,
    local: u16,
}

impl std::fmt::Debug for MuxStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MuxStream")
            .field("local", &self.local)
            .finish()
    }
}

impl MuxStream {
    fn reset(reason: &str) -> io::Error {
        let mut message = "the device closed the connection".to_owned();
        if !reason.is_empty() {
            message = format!("{message}: {reason}");
        }
        io::Error::new(io::ErrorKind::ConnectionReset, message)
    }
}

impl AsyncRead for MuxStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = lock(&self.state);
        let dead = state.check();
        let c = state.connections.get_mut(&self.local).expect("our own");
        if c.incoming.is_empty() {
            return match (&c.phase, dead) {
                (Phase::Ended, _) => Poll::Ready(Ok(())),
                // What the device had to say was read: a reset then is an end, as a socket
                // of usbmuxd's shows it.
                (Phase::Reset(_), _) => Poll::Ready(Ok(())),
                (_, Err(error)) => Poll::Ready(Err(error)),
                (_, Ok(())) => {
                    c.reader = Some(cx.waker().clone());
                    Poll::Pending
                }
            };
        }
        while buffer.remaining() > 0 && !c.incoming.is_empty() {
            let (front, _) = c.incoming.as_slices();
            let count = front.len().min(buffer.remaining());
            buffer.put_slice(&front[..count]);
            c.incoming.drain(..count);
        }
        // Tell the device to go on once it may have stopped for lack of room.
        let room = WINDOW.saturating_sub(c.incoming.len());
        if c.advertised < WINDOW / 2 && room >= WINDOW / 2 && c.phase == Phase::Open {
            state.segment(self.local, ACK, &[]);
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for MuxStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut state = lock(&self.state);
        state.check()?;
        let c = state.connections.get_mut(&self.local).expect("our own");
        if let Phase::Reset(reason) = &c.phase {
            return Poll::Ready(Err(Self::reset(reason)));
        }
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let room = c.peer_window.saturating_sub(c.in_flight()) as usize;
        if room == 0 {
            c.writer = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let count = data.len().min(room).min(MAX_PAYLOAD);
        // ACK alone: the device resets a connection whose data also carries PSH.
        state.segment(self.local, ACK, &data[..count]);
        Poll::Ready(Ok(count))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

impl Drop for MuxStream {
    fn drop(&mut self) {
        let mut state = lock(&self.state);
        let open = state
            .connections
            .get(&self.local)
            .is_some_and(|c| !matches!(c.phase, Phase::Reset(_)));
        if open && state.dead.is_none() {
            state.segment(self.local, RST, &[]);
        }
        state.connections.remove(&self.local);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A device at the other end of the pipes: port 7 echoes, port 9 sends BLOB then ends,
    /// any other port is refused. It checks what it receives as an iPhone does.
    struct FakePhone {
        to_host: Mutex<mpsc::Receiver<Vec<u8>>>,
        from_host: Mutex<Phone>,
    }

    struct Phone {
        out: Option<mpsc::Sender<Vec<u8>>>,
        packets: Packets,
        sent: u16,
        window: u32,
        /// Per local port: device port, our seq, their next seq, what is left to send, room.
        open: HashMap<u16, (u16, u32, u32, VecDeque<u8>, u32)>,
        last_transfer_full: bool,
        /// Never answers the version packet.
        silent: bool,
        errors: Vec<String>,
    }

    fn blob() -> Vec<u8> {
        (0..1_000_003u32).map(|i| ((i * 31) >> 3) as u8).collect()
    }

    impl Phone {
        fn packet(&mut self, protocol: u32, payload: &[u8]) {
            let mut p = Vec::new();
            p.extend(protocol.to_be_bytes());
            p.extend(((HEADER + payload.len()) as u32).to_be_bytes());
            p.extend(0xface_faceu32.to_be_bytes());
            p.extend(self.sent.to_be_bytes());
            p.extend(0u16.to_be_bytes());
            p.extend(payload);
            self.sent += 1;
            // Cut in transfers that ignore packet boundaries, as long packets are.
            for part in p.chunks(16384) {
                self.transfer(part.to_vec());
            }
        }

        fn transfer(&self, data: Vec<u8>) {
            if let Some(out) = &self.out {
                let _ = out.send(data);
            }
        }

        fn tcp(&mut self, local: u16, flags: u8, data: &[u8]) {
            let window = self.window as usize;
            let (port, seq, ack, ..) = self.open[&local];
            let segment = tcp_segment(port, local, seq, ack, flags, window, data);
            self.packet(TCP, &segment);
        }

        fn pump(&mut self, local: u16) {
            loop {
                let c = self.open.get_mut(&local).unwrap();
                let count = c.3.len().min(c.4 as usize).min(9000);
                if count == 0 {
                    return;
                }
                let data: Vec<u8> = c.3.drain(..count).collect();
                c.4 -= count as u32;
                self.tcp(local, ACK, &data);
                let c = self.open.get_mut(&local).unwrap();
                c.1 = c.1.wrapping_add(count as u32);
                if c.3.is_empty() && c.0 == 9 {
                    self.tcp(local, ACK | FIN, &[]);
                }
            }
        }

        fn receive(&mut self, transfer: &[u8]) {
            if self.last_transfer_full && !transfer.is_empty() {
                self.errors
                    .push("no empty transfer after a full one".into());
            }
            self.last_transfer_full =
                !transfer.is_empty() && transfer.len().is_multiple_of(USB_PACKET);
            self.packets.push(transfer);
            while let Some((protocol, _, p)) = self.packets.next().unwrap() {
                match protocol {
                    VERSION if self.silent => {}
                    VERSION => {
                        let mut answer = Vec::new();
                        for word in [VERSION, 20, 2, 0, 0] {
                            answer.extend(word.to_be_bytes());
                        }
                        self.transfer(answer);
                    }
                    SETUP => assert_eq!(p, [7]),
                    TCP => {
                        let local = u16::from_be_bytes([p[0], p[1]]);
                        let port = u16::from_be_bytes([p[2], p[3]]);
                        let seq = u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
                        let ack = u32::from_be_bytes([p[8], p[9], p[10], p[11]]);
                        let window = u32::from(u16::from_be_bytes([p[14], p[15]])) << 8;
                        let data = &p[TCP_HEADER..];
                        match p[13] {
                            SYN if port == 7 || port == 9 => {
                                let send = if port == 9 {
                                    blob().into()
                                } else {
                                    VecDeque::new()
                                };
                                self.open.insert(local, (port, 0, 1, send, 0));
                                self.tcp(local, SYN | ACK, &[]);
                                self.open.get_mut(&local).unwrap().1 = 1;
                            }
                            SYN => {
                                self.open.insert(local, (port, 0, 1, VecDeque::new(), 0));
                                self.tcp(local, RST, b"\x01no one there");
                                self.open.remove(&local);
                            }
                            ACK => {
                                let Some(c) = self.open.get_mut(&local) else {
                                    continue;
                                };
                                if seq != c.2 {
                                    self.errors.push(format!("seq {seq}, expected {}", c.2));
                                }
                                c.2 = c.2.wrapping_add(data.len() as u32);
                                c.4 = window.saturating_sub(c.1.wrapping_sub(ack));
                                if !data.is_empty() {
                                    if c.0 == 7 {
                                        c.3.extend(data);
                                    }
                                    self.tcp(local, ACK, &[]);
                                }
                                self.pump(local);
                            }
                            RST => {
                                self.open.remove(&local);
                            }
                            flags => self.errors.push(format!("flags {flags:#x}")),
                        }
                    }
                    other => self.errors.push(format!("protocol {other}")),
                }
            }
        }
    }

    impl Pipes for FakePhone {
        fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
            let data = self
                .to_host
                .lock()
                .unwrap()
                .recv()
                .map_err(|_| io::Error::new(io::ErrorKind::NotConnected, "unplugged"))?;
            buffer[..data.len()].copy_from_slice(&data);
            Ok(data.len())
        }

        fn write(&self, data: &[u8]) -> io::Result<()> {
            self.from_host.lock().unwrap().receive(data);
            Ok(())
        }

        fn stop(&self) {
            self.from_host.lock().unwrap().out = None;
        }
    }

    fn phone(window: u32) -> (Arc<FakePhone>, Mux) {
        let phone = fake(window, false);
        let mux = Mux::start(phone.clone()).unwrap();
        (phone, mux)
    }

    fn fake(window: u32, silent: bool) -> Arc<FakePhone> {
        let (out, to_host) = mpsc::channel();
        Arc::new(FakePhone {
            to_host: Mutex::new(to_host),
            from_host: Mutex::new(Phone {
                out: Some(out),
                packets: Packets::default(),
                sent: 0,
                window,
                open: HashMap::new(),
                last_transfer_full: false,
                silent,
                errors: Vec::new(),
            }),
        })
    }

    fn assert_no_errors(phone: &FakePhone) {
        assert_eq!(phone.from_host.lock().unwrap().errors, Vec::<String>::new());
    }

    #[tokio::test]
    async fn echoes_more_than_every_window_and_packet() {
        let (phone, mux) = phone(64 << 10);
        let stream = mux.connect(7).await.unwrap();
        let (mut read, mut write) = tokio::io::split(stream);
        let sent = blob();
        let expected = sent.clone();
        let writing = tokio::spawn(async move {
            write.write_all(&sent).await.unwrap();
            write
        });
        let mut received = vec![0; expected.len()];
        read.read_exact(&mut received).await.unwrap();
        assert!(received == expected);
        writing.await.unwrap();
        assert_no_errors(&phone);
    }

    #[tokio::test]
    async fn reads_to_the_end_when_the_device_closes() {
        let (phone, mux) = phone(64 << 10);
        let mut stream = mux.connect(9).await.unwrap();
        // Let the device fill our window: it must resume when we read.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut received = Vec::new();
        stream.read_to_end(&mut received).await.unwrap();
        assert!(received == blob());
        assert_no_errors(&phone);
    }

    #[tokio::test]
    async fn connections_do_not_mix_and_close_on_drop() {
        let (phone, mux) = phone(64 << 10);
        let mut a = mux.connect(7).await.unwrap();
        let mut b = mux.connect(7).await.unwrap();
        a.write_all(b"first").await.unwrap();
        b.write_all(b"other").await.unwrap();
        let (mut x, mut y) = ([0; 5], [0; 5]);
        b.read_exact(&mut y).await.unwrap();
        a.read_exact(&mut x).await.unwrap();
        assert_eq!((&x, &y), (b"first", b"other"));
        drop((a, b));
        // A third connection comes after the two resets.
        let _c = mux.connect(7).await.unwrap();
        assert_eq!(phone.from_host.lock().unwrap().open.len(), 1);
        assert_no_errors(&phone);
    }

    #[tokio::test]
    async fn a_full_usb_packet_is_followed_by_an_empty_transfer() {
        let (phone, mux) = phone(64 << 10);
        let mut stream = mux.connect(7).await.unwrap();
        for _ in 0..3 {
            let data = vec![5; USB_PACKET - HEADER - TCP_HEADER];
            stream.write_all(&data).await.unwrap();
            let mut back = vec![0; data.len()];
            stream.read_exact(&mut back).await.unwrap();
        }
        assert_no_errors(&phone);
    }

    #[tokio::test]
    async fn a_refused_port_gives_the_reason() {
        let (_phone, mux) = phone(64 << 10);
        let error = mux.connect(8).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
        assert!(error.to_string().contains("no one there"), "{error}");
        assert!(mux.alive());
    }

    #[tokio::test]
    async fn unplugging_ends_every_connection() {
        let (phone, mux) = phone(64 << 10);
        let mut stream = mux.connect(7).await.unwrap();
        let waiting = tokio::spawn(async move { stream.read_u8().await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        phone.from_host.lock().unwrap().out = None;
        let error = waiting.await.unwrap().unwrap_err();
        assert!(error.to_string().contains("unplugged"), "{error}");
        assert!(!mux.alive());
        assert!(mux.connect(7).await.is_err());
    }

    #[test]
    fn a_silent_device_is_given_up_and_its_pipes_stopped() {
        let phone = fake(64 << 10, true);
        let error = Mux::start(phone.clone()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(phone.from_host.lock().unwrap().out.is_none());
    }

    #[test]
    fn a_stream_out_of_step_is_an_error() {
        let mut packets = Packets::default();
        packets.push(&[0, 0, 0, 6, 0xff, 0, 0, 0]);
        assert!(packets.next().is_err());
    }
}
