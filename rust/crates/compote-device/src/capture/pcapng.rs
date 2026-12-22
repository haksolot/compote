//! The pcapng format (draft-ietf-opsawg-pcapng), as much of it as a capture needs. Unlike
//! pcap, it takes packets of several link types in one file, and a comment on each.

use std::io::{self, Write};

use super::{Direction, Packet};

/// An Ethernet header, then what its type says.
pub const LINKTYPE_ETHERNET: u16 = 1;
/// An IPv4 or IPv6 packet.
pub const LINKTYPE_RAW: u16 = 101;
/// Kept for private use: Wireshark shows the bytes without reading anything into them.
pub const LINKTYPE_USER0: u16 = 147;

/// Four bytes that say the direction, then a Bluetooth HCI packet after its H4 indicator.
pub const LINKTYPE_BLUETOOTH_HCI_H4_WITH_PHDR: u16 = 201;

const SECTION_HEADER: u32 = 0x0A0D_0D0A;
const INTERFACE_DESCRIPTION: u32 = 1;
const ENHANCED_PACKET: u32 = 6;

const BYTE_ORDER_MAGIC: u32 = 0x1A2B_3C4D;

const OPT_END: u16 = 0;
const OPT_COMMENT: u16 = 1;
const SHB_USERAPPL: u16 = 4;
const IF_NAME: u16 = 2;
const EPB_FLAGS: u16 = 2;

/// Writes one section, in little-endian order.
pub struct Writer<W> {
    out: W,
    /// The interfaces described so far. A packet designates its own by its rank.
    interfaces: Vec<(String, u16)>,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> io::Result<Self> {
        let mut writer = Self {
            out,
            interfaces: Vec::new(),
        };
        let mut body = BYTE_ORDER_MAGIC.to_le_bytes().to_vec();
        body.extend(1u16.to_le_bytes());
        body.extend(0u16.to_le_bytes());
        // The length of the section: not known.
        body.extend((-1i64).to_le_bytes());
        let application = concat!("compote ", env!("CARGO_PKG_VERSION"));
        option(&mut body, SHB_USERAPPL, application.as_bytes());
        end_options(&mut body);
        writer.block(SECTION_HEADER, &body)?;
        Ok(writer)
    }

    /// Writes `packet`, after the description of its interface if it is the first one there.
    pub fn packet(&mut self, packet: &Packet) -> io::Result<()> {
        let interface = self.interface(&packet.interface, packet.link_type)?;
        let length = u32::try_from(packet.data.len()).map_err(io::Error::other)?;
        let mut body = interface.to_le_bytes().to_vec();
        body.extend(((packet.time >> 32) as u32).to_le_bytes());
        body.extend((packet.time as u32).to_le_bytes());
        // Captured, then original length.
        body.extend(length.to_le_bytes());
        body.extend(length.to_le_bytes());
        body.extend(&packet.data);
        pad(&mut body);
        if let Some(direction) = packet.direction {
            let flags: u32 = match direction {
                Direction::In => 0b01,
                Direction::Out => 0b10,
            };
            option(&mut body, EPB_FLAGS, &flags.to_le_bytes());
        }
        if let Some(comment) = &packet.comment {
            option(&mut body, OPT_COMMENT, comment.as_bytes());
        }
        if packet.direction.is_some() || packet.comment.is_some() {
            end_options(&mut body);
        }
        self.block(ENHANCED_PACKET, &body)
    }

    /// The rank of an interface, described now if it is new. One that carries two link types
    /// is described twice, since a description has a single one.
    fn interface(&mut self, name: &str, link_type: u16) -> io::Result<u32> {
        let known = self
            .interfaces
            .iter()
            .position(|(n, l)| n == name && *l == link_type);
        let index = match known {
            Some(index) => index,
            None => {
                let mut body = link_type.to_le_bytes().to_vec();
                body.extend(0u16.to_le_bytes());
                // Packets are not cut. Times are in microseconds, the default.
                body.extend(0u32.to_le_bytes());
                option(&mut body, IF_NAME, name.as_bytes());
                end_options(&mut body);
                self.block(INTERFACE_DESCRIPTION, &body)?;
                self.interfaces.push((name.to_owned(), link_type));
                self.interfaces.len() - 1
            }
        };
        Ok(index as u32)
    }

    /// Writes a block at once, and lets a program that reads the output have it now.
    fn block(&mut self, kind: u32, body: &[u8]) -> io::Result<()> {
        // The type, and the length at both ends.
        let length = u32::try_from(body.len() + 12).map_err(io::Error::other)?;
        let mut block = Vec::with_capacity(body.len() + 12);
        block.extend(kind.to_le_bytes());
        block.extend(length.to_le_bytes());
        block.extend(body);
        block.extend(length.to_le_bytes());
        self.out.write_all(&block)?;
        self.out.flush()
    }
}

/// Zeros up to a multiple of 4 bytes. Everything before the data and the options of a block
/// is a multiple of 4 already.
fn pad(body: &mut Vec<u8>) {
    body.resize(body.len().next_multiple_of(4), 0);
}

fn option(body: &mut Vec<u8>, code: u16, value: &[u8]) {
    // Names and comments are far shorter than this.
    let value = &value[..value.len().min(u16::MAX.into())];
    body.extend(code.to_le_bytes());
    body.extend((value.len() as u16).to_le_bytes());
    body.extend(value);
    pad(body);
}

fn end_options(body: &mut Vec<u8>) {
    option(body, OPT_END, &[]);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    pub enum Block {
        Section,
        Interface {
            link_type: u16,
            name: String,
        },
        Packet {
            interface: u32,
            time: u64,
            data: Vec<u8>,
            flags: Option<u32>,
            comment: Option<String>,
        },
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn options(mut bytes: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut options = Vec::new();
        while !bytes.is_empty() {
            let (code, length) = (u16_at(bytes, 0), u16_at(bytes, 2) as usize);
            if code == OPT_END {
                assert_eq!((length, bytes.len()), (0, 4), "opt_endofopt is last");
                return options;
            }
            options.push((code, bytes[4..4 + length].to_vec()));
            let next = 4 + length.next_multiple_of(4);
            assert!(bytes[4 + length..next].iter().all(|b| *b == 0));
            bytes = &bytes[next..];
        }
        assert!(options.is_empty(), "no opt_endofopt");
        options
    }

    fn value(options: &[(u16, Vec<u8>)], code: u16) -> Option<Vec<u8>> {
        options.iter().find(|o| o.0 == code).map(|o| o.1.clone())
    }

    /// The blocks of `file`, which panics on anything the specification doesn't allow.
    pub fn read(mut file: &[u8]) -> Vec<Block> {
        let mut blocks = Vec::new();
        let mut interfaces = 0;
        while !file.is_empty() {
            let (kind, length) = (u32_at(file, 0), u32_at(file, 4) as usize);
            assert_eq!(length % 4, 0);
            assert_eq!(u32_at(file, length - 4) as usize, length);
            let body = &file[8..length - 4];
            assert_eq!(blocks.is_empty(), kind == SECTION_HEADER);
            blocks.push(match kind {
                SECTION_HEADER => {
                    assert_eq!(u32_at(body, 0), BYTE_ORDER_MAGIC);
                    assert_eq!((u16_at(body, 4), u16_at(body, 6)), (1, 0));
                    assert_eq!(body[8..16], [0xFF; 8]);
                    options(&body[16..]);
                    Block::Section
                }
                INTERFACE_DESCRIPTION => {
                    interfaces += 1;
                    let name = value(&options(&body[8..]), IF_NAME).unwrap();
                    Block::Interface {
                        link_type: u16_at(body, 0),
                        name: String::from_utf8(name).unwrap(),
                    }
                }
                ENHANCED_PACKET => {
                    let interface = u32_at(body, 0);
                    assert!(interface < interfaces, "described before its packets");
                    let length = u32_at(body, 12) as usize;
                    assert_eq!(u32_at(body, 16) as usize, length);
                    let options = options(&body[20 + length.next_multiple_of(4)..]);
                    Block::Packet {
                        interface,
                        time: u64::from(u32_at(body, 4)) << 32 | u64::from(u32_at(body, 8)),
                        data: body[20..20 + length].to_vec(),
                        flags: value(&options, EPB_FLAGS).map(|v| u32_at(&v, 0)),
                        comment: value(&options, OPT_COMMENT)
                            .map(|v| String::from_utf8(v).unwrap()),
                    }
                }
                kind => panic!("block {kind:#x}"),
            });
            file = &file[length..];
        }
        blocks
    }

    fn packet() -> Packet {
        Packet {
            interface: "en0".into(),
            link_type: LINKTYPE_ETHERNET,
            time: 0x0006_4567_89AB_CDEF,
            direction: Some(Direction::Out),
            comment: Some("Hello".into()),
            data: vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE],
        }
    }

    #[test]
    fn blocks_are_those_of_the_specification() {
        let mut file = Vec::new();
        let mut writer = Writer::new(&mut file).unwrap();
        writer.packet(&packet()).unwrap();

        let application = concat!("compote ", env!("CARGO_PKG_VERSION")).as_bytes();
        let padded = application.len().next_multiple_of(4);
        let section = 28 + 4 + padded + 4;
        let mut expected = vec![0x0A, 0x0D, 0x0D, 0x0A, section as u8, 0, 0, 0];
        expected.extend([0x4D, 0x3C, 0x2B, 0x1A, 1, 0, 0, 0]);
        expected.extend([0xFF; 8]);
        expected.extend([4, 0, application.len() as u8, 0]);
        expected.extend(application);
        expected.resize(28 + padded, 0);
        expected.extend([0, 0, 0, 0, section as u8, 0, 0, 0]);
        #[rustfmt::skip]
        expected.extend([
            // Interface description: Ethernet, reserved, no snapshot length.
            1, 0, 0, 0, 32, 0, 0, 0,
            1, 0, 0, 0, 0, 0, 0, 0,
            // if_name, "en0" and its padding, the end of the options.
            2, 0, 3, 0, b'e', b'n', b'0', 0,
            0, 0, 0, 0, 32, 0, 0, 0,
            // Enhanced packet: interface 0, the time's high then low half, both lengths.
            6, 0, 0, 0, 64, 0, 0, 0,
            0, 0, 0, 0,
            0x67, 0x45, 0x06, 0x00, 0xEF, 0xCD, 0xAB, 0x89,
            5, 0, 0, 0, 5, 0, 0, 0,
            0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0, 0, 0,
            // epb_flags: outbound.
            2, 0, 4, 0, 2, 0, 0, 0,
            // opt_comment.
            1, 0, 5, 0, b'H', b'e', b'l', b'l', b'o', 0, 0, 0,
            0, 0, 0, 0, 64, 0, 0, 0,
        ]);
        assert_eq!(file, expected);
    }

    #[test]
    fn an_interface_is_described_once_per_link_type() {
        let mut file = Vec::new();
        let mut writer = Writer::new(&mut file).unwrap();
        let (ethernet, mut raw) = (packet(), packet());
        raw.link_type = LINKTYPE_RAW;
        raw.direction = None;
        raw.comment = None;
        for packet in [&ethernet, &raw, &ethernet] {
            writer.packet(packet).unwrap();
        }
        let described = |link_type| Block::Interface {
            link_type,
            name: "en0".into(),
        };
        let written = |interface, packet: &Packet| Block::Packet {
            interface,
            time: packet.time,
            data: packet.data.clone(),
            flags: packet.direction.map(|_| 2),
            comment: packet.comment.clone(),
        };
        assert_eq!(
            read(&file),
            [
                Block::Section,
                described(LINKTYPE_ETHERNET),
                written(0, &ethernet),
                described(LINKTYPE_RAW),
                written(1, &raw),
                written(0, &ethernet),
            ]
        );
    }
}
