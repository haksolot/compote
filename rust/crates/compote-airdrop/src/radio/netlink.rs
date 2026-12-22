//! Netlink, by which the kernel is asked about its interfaces and cards and told to change them:
//! messages built and read, and the socket that carries them.

use std::{io, os::fd::OwnedFd, time::Duration};

use rustix::net::{
    AddressFamily, Protocol, RecvFlags, SendFlags, SocketFlags, SocketType, bind,
    netlink::SocketAddrNetlink,
    recv, send, socket_with,
    sockopt::{Timeout, set_socket_timeout},
};
use uuid::Uuid;

pub const DUMP: u16 = 0x300;
const REQUEST: u16 = 1;
const ACK: u16 = 4;
/// The types of the messages that end an answer.
const ERROR: u16 = 2;
const DONE: u16 = 3;
/// Generic netlink's own family, which gives the number of the others.
const CONTROL: u16 = 16;
const GET_FAMILY: u8 = 3;
const FAMILY_ID: u16 = 1;
const FAMILY_NAME: u16 = 2;

/// Attributes, one after another.
#[derive(Default)]
pub struct Attrs(pub Vec<u8>);

impl Attrs {
    pub fn bytes(mut self, kind: u16, value: &[u8]) -> Attrs {
        let length = (4 + value.len()) as u16;
        self.0.extend(length.to_ne_bytes());
        self.0.extend(kind.to_ne_bytes());
        self.0.extend(value);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self
    }

    pub fn u32(self, kind: u16, value: u32) -> Attrs {
        self.bytes(kind, &value.to_ne_bytes())
    }

    /// Text, with the zero that ends it.
    pub fn text(self, kind: u16, value: &str) -> Attrs {
        self.bytes(kind, &[value.as_bytes(), &[0]].concat())
    }

    pub fn flag(self, kind: u16) -> Attrs {
        self.bytes(kind, &[])
    }

    pub fn nested(self, kind: u16, value: Attrs) -> Attrs {
        self.bytes(kind | 0x8000, &value.0)
    }
}

/// Reads attributes: the type of each, without its two flags, and its value. It ends at the
/// first that is cut short.
pub fn attrs(mut bytes: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let header: [u8; 4] = *bytes.first_chunk()?;
        let length = usize::from(u16::from_ne_bytes([header[0], header[1]]));
        let kind = u16::from_ne_bytes([header[2], header[3]]) & 0x3fff;
        let value = bytes.get(4..length)?;
        bytes = bytes.get(length.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, value))
    })
}

pub fn attr(bytes: &[u8], kind: u16) -> Option<&[u8]> {
    attrs(bytes).find(|(k, _)| *k == kind).map(|(_, v)| v)
}

pub fn as_u32(value: &[u8]) -> Option<u32> {
    value.try_into().ok().map(u32::from_ne_bytes)
}

pub fn as_text(value: &[u8]) -> String {
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    String::from_utf8_lossy(&value[..end]).into_owned()
}

pub fn message(kind: u16, flags: u16, sequence: u32, body: &[u8]) -> Vec<u8> {
    let mut out = ((16 + body.len()) as u32).to_ne_bytes().to_vec();
    out.extend(kind.to_ne_bytes());
    out.extend((REQUEST | ACK | flags).to_ne_bytes());
    out.extend(sequence.to_ne_bytes());
    out.extend([0; 4]);
    out.extend(body);
    out
}

/// Adds the bodies of the answers to `sequence` in a datagram. Whether the last one was there.
pub fn answers(mut bytes: &[u8], sequence: u32, out: &mut Vec<Vec<u8>>) -> io::Result<bool> {
    while let Some(header) = bytes.first_chunk::<16>() {
        let word = |at: usize| u32::from_ne_bytes([0, 1, 2, 3].map(|n| header[at + n]));
        let length = word(0) as usize;
        let Some(body) = bytes.get(16..length) else {
            return Err(io::Error::other("the kernel's answer is cut short"));
        };
        let kind = u16::from_ne_bytes([header[4], header[5]]);
        if word(8) == sequence {
            match kind {
                ERROR | DONE => {
                    let code = body.first_chunk().map_or(0, |c| i32::from_ne_bytes(*c));
                    return match code {
                        ..0 => Err(io::Error::from_raw_os_error(code.saturating_neg())),
                        _ => Ok(true),
                    };
                }
                _ => out.push(body.to_vec()),
            }
        }
        bytes = bytes.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    Ok(false)
}

pub struct Socket {
    fd: OwnedFd,
    sequence: u32,
}

impl Socket {
    fn open(protocol: Option<Protocol>) -> io::Result<Socket> {
        let flags = SocketFlags::CLOEXEC;
        let fd = socket_with(AddressFamily::NETLINK, SocketType::RAW, flags, protocol)?;
        // The kernel answers at once, or something is wrong.
        set_socket_timeout(&fd, Timeout::Recv, Some(Duration::from_secs(10)))?;
        Ok(Socket { fd, sequence: 0 })
    }

    /// About network interfaces: rtnetlink, whose number is 0.
    pub fn route() -> io::Result<Socket> {
        Socket::open(None)
    }

    pub fn request(&mut self, kind: u16, flags: u16, body: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        self.sequence += 1;
        let message = message(kind, flags, self.sequence, body);
        send(&self.fd, &message, SendFlags::empty())?;
        let mut found = Vec::new();
        let mut buffer = vec![0; 64 << 10];
        loop {
            let (_, length) = recv(&self.fd, &mut buffer[..], RecvFlags::TRUNC)?;
            let Some(datagram) = buffer.get(..length) else {
                return Err(io::Error::other("the kernel's answer is too long"));
            };
            if answers(datagram, self.sequence, &mut found)? {
                return Ok(found);
            }
        }
    }
}

/// A family of generic netlink, such as nl80211.
pub struct Generic {
    socket: Socket,
    family: u16,
}

impl Generic {
    pub fn open(family: &str) -> io::Result<Generic> {
        let mut socket = Socket::open(Some(rustix::net::netlink::GENERIC))?;
        // An interface goes with the socket that owns it, which the kernel knows by its number
        // alone: a socket of the same number in another network namespace takes it away too. The
        // number is the process's by default, which a container has as well.
        let number = Uuid::new_v4().as_u128() as u32 | 1 << 31;
        bind(&socket.fd, &SocketAddrNetlink::new(number, 0))?;
        let mut body = vec![GET_FAMILY, 1, 0, 0];
        body.extend(Attrs::default().text(FAMILY_NAME, family).0);
        let found = socket.request(CONTROL, 0, &body)?;
        let id = found.iter().find_map(|m| attr(m.get(4..)?, FAMILY_ID));
        let id = id.and_then(|v| v.try_into().ok()).map(u16::from_ne_bytes);
        let family = id.ok_or(io::ErrorKind::NotFound)?;
        Ok(Generic { socket, family })
    }

    /// The attributes of each answer.
    pub fn request(&mut self, command: u8, flags: u16, attrs: Attrs) -> io::Result<Vec<Vec<u8>>> {
        let body = [&[command, 0, 0, 0], &attrs.0[..]].concat();
        let mut found = self.socket.request(self.family, flags, &body)?;
        for message in &mut found {
            message.drain(..message.len().min(4));
        }
        Ok(found)
    }
}
