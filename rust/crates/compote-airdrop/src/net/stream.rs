//! Connections, as the program sees them.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use smoltcp::socket::tcp::{RecvError, State as Tcp};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::{Connection, Handle, MAX_OPENED, Shared, Stage};
use crate::awdl::MacAddr;

/// A TCP connection. Dropping it closes it, after what was written.
pub struct Stream {
    shared: Arc<Shared>,
    handle: smoltcp::iface::SocketHandle,
}

/// Takes connections, and announces the service that AirDrop's senders look for. Dropping it
/// withdraws the service; the connections that were accepted go on.
pub struct Listener(Arc<Shared>);

fn over() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "the network is no more")
}

impl Handle {
    /// The name of the service that a [`Listener`] announces, made by chance for each
    /// [`Network`](super::Network). It is for [`Device::id`](crate::Device::id).
    pub fn id(&self) -> String {
        self.0.state().id.clone()
    }

    pub fn peers(&self) -> Vec<MacAddr> {
        self.0.state().peers.keys().copied().collect()
    }

    /// Listens on `port`, [`PORT`](super::PORT) for a receiver whose records may be lost.
    /// There is one listener at a time.
    pub fn listen(&self, port: u16) -> io::Result<Listener> {
        let mut state = self.0.state();
        if state.is_over {
            return Err(over());
        }
        if port == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if state.listening.is_some() {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        state.listening = Some(port);
        state.announced_port = port;
        state.goodbye = None;
        state.announce.restart(0);
        drop(state);
        self.0.work.notify_one();
        Ok(Listener(self.0.clone()))
    }

    /// Opens a connection to a peer. It fails when the peer refuses it, or says nothing for
    /// 20 s.
    pub async fn connect(&self, peer: MacAddr, port: u16) -> io::Result<Stream> {
        let stream = self.open(peer, port)?;
        self.0.work.notify_one();
        std::future::poll_fn(|context| {
            let mut state = stream.shared.state();
            let socket = state.socket(stream.handle);
            match socket.state() {
                Tcp::SynSent | Tcp::SynReceived => {
                    socket.register_send_waker(context.waker());
                    Poll::Pending
                }
                Tcp::Closed => Poll::Ready(Err(io::Error::from(io::ErrorKind::ConnectionRefused))),
                _ => Poll::Ready(Ok(())),
            }
        })
        .await?;
        Ok(stream)
    }

    fn open(&self, peer: MacAddr, port: u16) -> io::Result<Stream> {
        let mut state = self.0.state();
        if state.is_over {
            return Err(over());
        }
        if !state.peers.contains_key(&peer) {
            return Err(io::ErrorKind::HostUnreachable.into());
        }
        let opened = |c: &&Connection| !c.taken && c.stage == Stage::Held;
        if state.connections.iter().filter(opened).count() >= MAX_OPENED {
            return Err(io::Error::other("too many connections"));
        }
        // Those that are left are in use too. There are far more ports than connections.
        let local = loop {
            state.next_port = state.next_port.wrapping_add(1) | 0xc000;
            let port = state.next_port;
            let is_used = state.connections.iter().any(|c| {
                let socket: &smoltcp::socket::tcp::Socket = state.sockets.get(c.handle);
                socket.local_endpoint().is_some_and(|l| l.port == port)
            });
            if !is_used {
                break port;
            }
        };
        let handle = state.add_socket();
        let state = &mut *state;
        let socket: &mut smoltcp::socket::tcp::Socket = state.sockets.get_mut(handle);
        let to = (smoltcp::wire::IpAddress::from(peer.link_local()), port);
        let connected = socket.connect(state.interface.context(), to, local);
        if connected.is_err() {
            state.sockets.remove(handle);
            return Err(io::ErrorKind::InvalidInput.into());
        }
        state.connections.push(Connection {
            handle,
            peer: Some(peer),
            taken: false,
            stage: Stage::Held,
        });
        Ok(Stream {
            shared: self.0.clone(),
            handle,
        })
    }
}

impl Listener {
    /// The next connection, and the node it comes from.
    pub async fn accept(&self) -> io::Result<(MacAddr, Stream)> {
        let taken = self.0.when(|state| {
            if state.is_over {
                return Some(Err(over()));
            }
            let mut ready = state.connections.iter_mut();
            let c = ready.find(|c| c.stage == Stage::Ready)?;
            c.stage = Stage::Held;
            Some(Ok((c.peer?, c.handle)))
        });
        let (peer, handle) = taken.await?;
        let shared = self.0.clone();
        Ok((peer, Stream { shared, handle }))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.stop_listening();
        drop(state);
        self.0.work.notify_one();
    }
}

impl super::State {
    fn stop_listening(&mut self) {
        self.listening = None;
        self.say_goodbye();
        let super::State {
            connections,
            sockets,
            ..
        } = self;
        for c in connections {
            if c.taken && !matches!(c.stage, Stage::Held | Stage::Left { .. }) {
                sockets
                    .get_mut::<smoltcp::socket::tcp::Socket>(c.handle)
                    .abort();
                c.stage = Stage::Left { until: None };
            }
        }
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = self.shared.state();
        let socket = state.socket(self.handle);
        match socket.recv_slice(buffer.initialize_unfilled()) {
            Ok(0) if buffer.remaining() > 0 => {
                socket.register_recv_waker(context.waker());
                Poll::Pending
            }
            Ok(length) => {
                buffer.advance(length);
                drop(state);
                // There may be a wider window to announce.
                self.shared.work.notify_one();
                Poll::Ready(Ok(()))
            }
            Err(RecvError::Finished) => Poll::Ready(Ok(())),
            Err(RecvError::InvalidState) => Poll::Ready(Err(io::ErrorKind::ConnectionReset.into())),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut state = self.shared.state();
        let socket = state.socket(self.handle);
        match socket.send_slice(data) {
            Ok(0) if !data.is_empty() => {
                socket.register_send_waker(context.waker());
                Poll::Pending
            }
            Ok(length) => {
                drop(state);
                self.shared.work.notify_one();
                Poll::Ready(Ok(length))
            }
            Err(_) => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
        }
    }

    /// What is written goes by itself.
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.shared.state().socket(self.handle).close();
        self.shared.work.notify_one();
        Poll::Ready(Ok(()))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.socket(self.handle).close();
        let mut all = state.connections.iter_mut();
        if let Some(c) = all.find(|c| c.handle == self.handle) {
            c.stage = Stage::Left { until: None };
        }
        drop(state);
        self.shared.work.notify_one();
    }
}
