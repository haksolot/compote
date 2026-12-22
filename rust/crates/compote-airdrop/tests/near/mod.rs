//! Programs on a simulated air: compote's own network, and nodes that send what a test wrote.
//! Tokio's clock is paused and moves with the air's, by 1 ms at a time.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
    pin::pin,
    sync::Arc,
    task::{Context, Waker},
    time::Duration,
};

use compote_airdrop::{
    Answer, AskRequest, Device, Limits, Received, Receiver, Sender, TransferError,
    awdl::{Config, Event, Link, MacAddr},
    net::{Finder, Found, Handle, Listener, Network},
};
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};

use crate::air::{Air, Node, Wire, mac};

pub enum Program {
    Compote(Network<Wire>),
    /// Only the link: the test writes its packets, and reads those it hears.
    Raw(Link<Wire>),
}

impl Node for Program {
    type Event = Event;

    fn poll(&mut self, now: u64) -> io::Result<Vec<Event>> {
        match self {
            Self::Compote(network) => network.poll(now).map(|()| Vec::new()),
            Self::Raw(link) => link.poll(now),
        }
    }

    fn wake_at(&self, now: u64) -> u64 {
        match self {
            Self::Compote(network) => network.wake_at(now),
            Self::Raw(link) => link.wake_at(now),
        }
    }

    fn stirred(&self) -> bool {
        match self {
            Self::Compote(network) => {
                let mut context = Context::from_waker(Waker::noop());
                pin!(network.changed()).poll(&mut context).is_ready()
            }
            Self::Raw(_) => false,
        }
    }
}

pub type Near = RefCell<Air<Program>>;

/// A made-up name of a computer, that must never be on the air.
pub const HOST: &str = "made-up-host";

pub fn config(n: u8) -> Config {
    Config::new(mac(n), HOST, 44)
}

pub fn join(air: &Near, config: Config, ppm: i64) -> Handle {
    let mut handle = None;
    air.borrow_mut().add(ppm, |wire, now| {
        let network = Network::new(wire, config, now).unwrap();
        handle = Some(network.handle());
        Program::Compote(network)
    });
    handle.unwrap()
}

pub fn join_raw(air: &Near, config: Config, ppm: i64) -> usize {
    air.borrow_mut().add(ppm, |wire, now| {
        Program::Raw(Link::new(wire, config, now).unwrap())
    })
}

/// Sends an IPv6 packet from a raw node.
pub fn send_raw(air: &Near, by: usize, packet: &[u8]) {
    air.borrow_mut().with(by, |program, now| match program {
        Program::Raw(link) => {
            let _ = link.send(now, packet);
        }
        Program::Compote(_) => panic!("not a raw node"),
    });
}

/// The packets that a raw node heard since it was last asked.
pub fn heard_raw(air: &Near, by: usize) -> Vec<Vec<u8>> {
    let events = std::mem::take(&mut air.borrow_mut().stations[by].events);
    let packets = events.into_iter().filter_map(|(_, event)| match event {
        Event::Packet { packet, .. } => Some(packet),
        _ => None,
    });
    packets.collect()
}

/// Does `work` while time goes by on the air.
pub async fn on_air<T>(air: &Near, work: impl Future<Output = T>) -> T {
    on_air_at(air, Duration::from_micros(50), work).await
}

/// The same, with this much real time at least for each simulated millisecond.
pub async fn on_air_at<T>(air: &Near, real: Duration, work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    let (start, first) = (Instant::now(), air.borrow().now);
    loop {
        // Tokio's clock does not move by itself while a file is read or written on another
        // thread, and the sender's waits there for the air. Those threads get a little real
        // time in each step, so a slow computer only makes the simulated time longer.
        let step = std::time::Instant::now();
        while step.elapsed() < real {
            tokio::select! {
                biased;
                result = &mut work => return result,
                () = tokio::task::yield_now() => {}
            }
        }
        tokio::time::advance(Duration::from_millis(1)).await;
        let now = first + start.elapsed().as_micros() as u64;
        let mut air = air.borrow_mut();
        let before = air.now;
        air.run_for(now - before);
    }
}

pub fn device(name: &str, handle: &Handle) -> Device {
    Device {
        name: name.into(),
        model: "Example1,1".into(),
        id: handle.id(),
    }
}

pub struct Receiving {
    pub asked: mpsc::UnboundedReceiver<(MacAddr, AskRequest)>,
    pub ended: mpsc::UnboundedReceiver<Result<Received, TransferError>>,
    task: JoinHandle<()>,
}

impl Drop for Receiving {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A receiver called Desk, whose user takes everything into `into`.
pub fn receive(network: &Handle, port: u16, into: &Path) -> Receiving {
    let listener: Listener = network.listen(port).unwrap();
    let receiver = Arc::new(Receiver::new(device("Desk", network)).unwrap());
    let (tell_asked, asked) = mpsc::unbounded_channel();
    let (tell_ended, ended) = mpsc::unbounded_channel();
    let into: PathBuf = into.to_owned();
    let task = tokio::spawn(async move {
        while let Ok((peer, stream)) = listener.accept().await {
            let (receiver, into) = (receiver.clone(), into.clone());
            let (tell_asked, tell_ended) = (tell_asked.clone(), tell_ended.clone());
            tokio::spawn(async move {
                let ask = async |request: AskRequest| {
                    let _ = tell_asked.send((peer, request));
                    Answer::Accept {
                        into,
                        limits: Limits {
                            bytes: 60_000_000,
                            entries: 10,
                        },
                    }
                };
                let result = receiver.serve(peer.link_local().into(), stream, ask).await;
                let _ = tell_ended.send(result);
            });
        }
    });
    Receiving { asked, ended, task }
}

pub fn sender(network: &Handle) -> Arc<Sender> {
    Arc::new(Sender::new(device("Laptop", network)).unwrap())
}

/// The first receiver found, within a minute.
pub async fn find(network: &Handle, sender: &Arc<Sender>) -> Found {
    let mut finder = Finder::new(network.clone(), sender.clone());
    let found = tokio::time::timeout(Duration::from_secs(60), finder.next()).await;
    found.expect("nobody was found in a minute").unwrap()
}

/// Bytes that do not compress.
pub fn noise(size: usize) -> Vec<u8> {
    let mut state = 1u64;
    let bytes = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    });
    bytes.take(size).collect()
}

/// Sends one file, `film.mov`.
pub async fn send_film(
    network: &Handle,
    sender: &Sender,
    to: &Found,
    data: Vec<u8>,
) -> Result<(), TransferError> {
    let stream = network.connect(to.node, to.port).await;
    let stream = stream.map_err(TransferError::Connection)?;
    let files = vec![crate::common::file("film.mov", data.len() as u64)];
    let write = move |archive: &mut compote_airdrop::ArchiveWriter<_>| {
        let size = data.len() as u64;
        archive.file("./film.mov", size, std::time::UNIX_EPOCH, &data[..])
    };
    sender
        .send_files(stream, files, to.compression, write)
        .await
}

/// The frame carries UDP to or from the port of mDNS, read at its place in the frame.
pub fn is_mdns(frame: &[u8]) -> bool {
    // The MAC header is 24 bytes, the link's 16, IPv6's 40.
    let udp = frame.first() == Some(&0x08) && frame.get(46) == Some(&17);
    udp && frame.len() > 84 && (frame[80..82] == [0x14, 0xe9] || frame[82..84] == [0x14, 0xe9])
}
