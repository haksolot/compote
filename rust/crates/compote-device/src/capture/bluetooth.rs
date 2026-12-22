//! What the device's Bluetooth controller and iOS say to each other (HCI), from its
//! BTPacketLogger service: lockdown on USB, its shim in the tunnel over Wi-Fi. iOS sends it
//! only while Apple's Bluetooth logging profile is installed. The developer disk image isn't
//! needed.
//!
//! idevice's client opens the service, but its messages are read here. It gives the same
//! answer for a record that isn't a packet and for the end of the stream, and gives up on a
//! message too short to be a packet.

use std::time::Duration;

use anyhow::Result;
use idevice::{IdeviceError, IdeviceService, RsdService, bt_packet_logger::BtPacketLoggerClient};

use super::{
    Direction, Packet, Received, Source, now, pcapng::LINKTYPE_BLUETOOTH_HCI_H4_WITH_PHDR, refused,
};
use crate::{Link, info::is_utc_offset};

/// How long the device gets to start the service.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The length of the record, seconds and microseconds, 4 bytes each, then its kind.
const HEADER: usize = 13;

// The packet indicators of the Bluetooth Core Specification, volume 4, part A, section 2.
const H4_COMMAND: u8 = 0x01;
const H4_ACL: u8 = 0x02;
const H4_SYNCHRONOUS: u8 = 0x03;
const H4_EVENT: u8 = 0x04;

/// A running capture of the device's Bluetooth.
pub struct BluetoothPackets {
    client: BtPacketLoggerClient,
    clock: Clock,
}

/// Turns the time of a record into UTC.
///
/// iOS writes its local time there: seen on one iPhone (iOS 27.3), in one time zone, UTC+1.
struct Clock {
    /// Seconds from UTC to the device's time. None until it is worked out from a packet.
    offset: Option<i64>,
}

impl Clock {
    /// Microseconds since the Unix epoch for `local`, received at `now`.
    fn utc(&mut self, local: u64, now: u64) -> u64 {
        let offset = *self.offset.get_or_insert_with(|| guess_offset(local, now));
        local.saturating_add_signed(-offset * 1_000_000)
    }
}

/// The offset of a device that doesn't give it, in seconds: how far `local` is from this
/// computer's clock, to the nearest quarter of an hour, as time zones are. 0 if no time zone is
/// that far: one of the clocks is wrong.
fn guess_offset(local: u64, now: u64) -> i64 {
    const QUARTER: i64 = 15 * 60;
    let seconds = (local as i64 - now as i64) / 1_000_000;
    let offset = (seconds + QUARTER / 2).div_euclid(QUARTER) * QUARTER;
    if is_utc_offset(offset) { offset } else { 0 }
}

impl Link {
    /// Starts capturing the device's Bluetooth packets.
    pub async fn bluetooth_packets(&mut self) -> Result<BluetoothPackets> {
        let wifi = matches!(self, Link::Wifi { .. });
        let offset = self.utc_offset().await;
        tracing::debug!("offset from UTC given by the device: {offset:?} s");
        let connect = async {
            match self {
                Link::Usb(provider) => BtPacketLoggerClient::connect(provider).await,
                Link::Wifi { handle, handshake } => {
                    BtPacketLoggerClient::connect_rsd(handle, handshake).await
                }
            }
        };
        let client = tokio::time::timeout(TIMEOUT, connect)
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .map_err(|error| refused(error, wifi, "Bluetooth logging"))?;
        Ok(BluetoothPackets {
            client,
            clock: Clock { offset },
        })
    }
}

impl Source for BluetoothPackets {
    async fn next(&mut self) -> Result<Received> {
        // Unlike what follows, the length of the message is little-endian.
        let length = self.client.idevice.read_raw(2).await?;
        let length = u16::from_le_bytes(length[..].try_into()?);
        let message = self.client.idevice.read_raw(length.into()).await?;
        Ok(parse(&message, &mut self.clock).map_or(Received::Unreadable, Received::Packet))
    }
}

/// The packet of a message, a record of Apple's PacketLogger. None for the other kinds of
/// record: notes of iOS, and the link manager's packets, which have no place in H4.
fn parse(message: &[u8], clock: &mut Clock) -> Option<Packet> {
    let (header, payload) = message.split_at_checked(HEADER)?;
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("4 bytes"));
    let (indicator, direction) = match header[12] {
        0x00 => (H4_COMMAND, Direction::Out),
        0x01 => (H4_EVENT, Direction::In),
        0x02 => (H4_ACL, Direction::Out),
        0x03 => (H4_ACL, Direction::In),
        0x08 => (H4_SYNCHRONOUS, Direction::Out),
        0x09 => (H4_SYNCHRONOUS, Direction::In),
        _ => return None,
    };
    // Big-endian, 1 for a packet received from the controller. The list of link types at
    // tcpdump.org says the opposite, but libpcap writes it so and Wireshark reads it so.
    let received = u32::from(direction == Direction::In);
    let mut data = received.to_be_bytes().to_vec();
    data.push(indicator);
    data.extend(payload);
    Some(Packet {
        interface: "bluetooth".into(),
        link_type: LINKTYPE_BLUETOOTH_HCI_H4_WITH_PHDR,
        // The length at 0 is that of the record, which the message's own makes redundant.
        time: match number(4) {
            0 => now(),
            seconds => {
                let local = u64::from(seconds) * 1_000_000 + u64::from(number(8));
                clock.utc(local, now())
            }
        },
        direction: Some(direction),
        comment: None,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{
        Counts, End, Limits,
        pcapng::tests::{Block, read},
        record,
    };
    use idevice::Idevice;
    use tokio::io::AsyncWriteExt;

    fn utc() -> Clock {
        Clock { offset: Some(0) }
    }

    const COMMAND: u8 = 0x00;
    const EVENT: u8 = 0x01;
    const ACL_SENT: u8 = 0x02;
    const ACL_RECEIVED: u8 = 0x03;
    const NOTE: u8 = 0xFC;

    /// HCI_Reset, and the event that says it is done.
    const RESET: &[u8] = &[0x03, 0x0C, 0x00];
    const RESET_DONE: &[u8] = &[0x0E, 0x04, 0x01, 0x03, 0x0C, 0x00];
    /// A connection from 02:00:00:00:00:01, as handle 0x0040.
    const CONNECTED: &[u8] = &[
        0x03, 0x0B, 0x00, 0x40, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0x00,
    ];
    /// An ATT read of handle 3 on that connection, and its answer, "Hi".
    const READ: &[u8] = &[0x40, 0x00, 7, 0, 3, 0, 4, 0, 0x0A, 0x03, 0x00];
    const READ_DONE: &[u8] = &[0x40, 0x20, 7, 0, 3, 0, 4, 0, 0x0B, b'H', b'i'];

    /// A message as the device sends it, with its length.
    fn message(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut message = ((HEADER + payload.len()) as u16).to_le_bytes().to_vec();
        message.extend((9 + payload.len() as u32).to_be_bytes());
        message.extend(1_800_000_000u32.to_be_bytes());
        message.extend(250_000u32.to_be_bytes());
        message.push(kind);
        message.extend(payload);
        message
    }

    /// Records what a device that sends `stream`, then is unplugged, gives.
    async fn capture(stream: &[u8]) -> (Vec<u8>, Counts, End) {
        let (mut device, computer) = tokio::io::duplex(1 << 18);
        device.write_all(stream).await.unwrap();
        drop(device);
        let mut packets = BluetoothPackets {
            client: BtPacketLoggerClient::new(Idevice::new(Box::new(computer), "")),
            clock: utc(),
        };
        let mut file = Vec::new();
        let (counts, end) = record(
            &mut packets,
            &mut file,
            Limits::default(),
            std::future::pending(),
            |_| {},
        )
        .await
        .unwrap();
        (file, counts, end)
    }

    fn conversation() -> Vec<u8> {
        [
            message(COMMAND, RESET),
            message(EVENT, RESET_DONE),
            message(EVENT, CONNECTED),
            message(ACL_SENT, READ),
            message(ACL_RECEIVED, READ_DONE),
        ]
        .concat()
    }

    #[test]
    fn a_packet_is_that_of_the_message_byte_by_byte() {
        #[rustfmt::skip]
        let message = [
            0, 0, 0, 12,
            0x6B, 0x49, 0xD2, 0x00,
            0x00, 0x03, 0xD0, 0x90,
            0x00,
            0x03, 0x0C, 0x00,
        ];
        assert_eq!(
            parse(&message, &mut utc()).unwrap(),
            Packet {
                interface: "bluetooth".into(),
                link_type: 201,
                time: 1_800_000_000_250_000,
                direction: Some(Direction::Out),
                comment: None,
                data: vec![0, 0, 0, 0, 0x01, 0x03, 0x0C, 0x00],
            }
        );
    }

    /// UTC+1, UTC-3:30, UTC+5:30 and UTC.
    const OFFSETS: [i64; 4] = [3600, -12600, 19800, 0];
    const SENT: u64 = 1_800_000_000_250_000;

    #[test]
    fn a_time_is_brought_back_to_utc() {
        for offset in OFFSETS {
            let mut clock = Clock {
                offset: Some(offset),
            };
            let packet = parse(&message(COMMAND, RESET)[2..], &mut clock).unwrap();
            assert_eq!(packet.time as i64, SENT as i64 - offset * 1_000_000);
        }
    }

    #[test]
    fn an_offset_not_given_is_that_of_the_first_packet() {
        const SECOND: i64 = 1_000_000;
        for offset in OFFSETS {
            // The packet took a time to come, or the clocks differ.
            for late in [-300, 0, 2, 300] {
                let mut clock = Clock { offset: None };
                let local = SENT.saturating_add_signed(offset * SECOND);
                let now = SENT.saturating_add_signed(late * SECOND);
                assert_eq!(clock.utc(local, now), SENT, "{offset} {late}");
                // Kept, whatever the computer's clock becomes.
                assert_eq!(clock.utc(local + 1, 0), SENT + 1, "{offset} {late}");
            }
        }
        let mut wrong = Clock { offset: None };
        assert_eq!(wrong.utc(SENT, 0), SENT, "no time zone is that far");
    }

    #[test]
    fn a_record_without_a_time_has_that_of_the_computer() {
        let mut message = message(COMMAND, RESET);
        message[6..14].fill(0);
        for offset in [Some(3600), Some(-12600), None] {
            let mut clock = Clock { offset };
            let before = now();
            let time = parse(&message[2..], &mut clock).unwrap().time;
            assert!((before..=now()).contains(&time), "{offset:?}");
            assert_eq!(clock.offset, offset, "says nothing of the offset");
        }
    }

    #[test]
    fn each_kind_has_its_direction_and_indicator() {
        for (kind, start, direction) in [
            (0x00, [0, 0, 0, 0, 1], Direction::Out),
            (0x01, [0, 0, 0, 1, 4], Direction::In),
            (0x02, [0, 0, 0, 0, 2], Direction::Out),
            (0x03, [0, 0, 0, 1, 2], Direction::In),
            (0x08, [0, 0, 0, 0, 3], Direction::Out),
            (0x09, [0, 0, 0, 1, 3], Direction::In),
        ] {
            let packet = parse(&message(kind, &[0xAA])[2..], &mut utc()).unwrap();
            assert_eq!(packet.data, [&start[..], &[0xAA]].concat(), "{kind}");
            assert_eq!(packet.direction, Some(direction), "{kind}");
        }
        for kind in [0x0A, 0x0B, 0xF7, NOTE, 0xFE] {
            assert!(
                parse(&message(kind, &[0xAA])[2..], &mut utc()).is_none(),
                "{kind}"
            );
        }
    }

    #[tokio::test]
    async fn what_is_not_a_packet_does_not_end_the_capture() {
        let mut stream = message(NOTE, b"a note");
        // Empty, and too short for a header.
        stream.extend([0, 0]);
        stream.extend([3, 0, 1, 2, 3]);
        // The longest message there is.
        let largest = vec![0xAA; usize::from(u16::MAX) - HEADER];
        stream.extend(message(ACL_SENT, &largest));
        stream.extend(message(COMMAND, RESET));
        // Unplugged in the middle of a message.
        stream.extend(&message(EVENT, RESET_DONE)[..9]);

        let (file, counts, end) = capture(&stream).await;
        assert!(matches!(end, End::Lost(_)));
        assert_eq!((counts.written, counts.unreadable), (2, 3));
        let blocks = read(&file);
        assert_eq!(
            blocks[1],
            Block::Interface {
                link_type: 201,
                name: "bluetooth".into()
            }
        );
        assert!(matches!(&blocks[2], Block::Packet { data, .. } if data[5..] == largest));
        assert!(matches!(&blocks[3], Block::Packet { data, .. } if data[5..] == *RESET));
    }

    /// Runs tshark, from the PATH or COMPOTE_TSHARK.
    #[tokio::test]
    #[ignore = "needs tshark"]
    async fn tshark_reads_a_conversation() {
        let (file, ..) = capture(&conversation()).await;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bluetooth.pcapng");
        std::fs::write(&path, file).unwrap();
        let tshark = std::env::var_os("COMPOTE_TSHARK").unwrap_or("tshark".into());
        let fields = [
            "frame.time_epoch",
            "frame.interface_name",
            "hci_h4.direction",
            "hci_h4.type",
            "frame.protocols",
            "bthci_cmd.opcode",
            "bthci_evt.code",
            "bthci_evt.bd_addr",
            "btatt.opcode",
            "_ws.malformed",
        ];
        let output = std::process::Command::new(tshark)
            .arg("-r")
            .arg(&path)
            .args(["-T", "fields", "-E", "separator=|"])
            .args(fields.iter().flat_map(|field| ["-e", field]))
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        println!("{text}{errors}");
        let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('|').collect()).collect();
        assert_eq!(lines.len(), 5);
        let column = |at: usize| lines.iter().map(|line| line[at]).collect::<Vec<_>>();
        assert!(column(1).iter().all(|name| *name == "bluetooth"));
        // Sent is 0 and received 1.
        assert_eq!(column(2), ["0x00", "0x01", "0x01", "0x00", "0x01"]);
        assert_eq!(column(3), ["0x01", "0x04", "0x04", "0x02", "0x02"]);
        assert_eq!(column(5)[0], "0x0c03");
        assert_eq!(column(6)[1..3], ["0x0e", "0x03"]);
        assert_eq!(column(7)[2], "02:00:00:00:00:01");
        assert_eq!(column(8)[3..], ["0x0a", "0x0b"]);
        assert!(column(9).iter().all(|malformed| malformed.is_empty()));
    }
}
