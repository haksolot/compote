//! The packets of the device's network interfaces, from its pcapd service: lockdown on USB,
//! its shim in the tunnel over Wi-Fi. The developer disk image isn't needed.
//!
//! idevice's client opens the service, but its messages are read here. It puts an Ethernet
//! header marked IPv4 before every packet without one, IPv6 included, and gives up on a
//! process name cut in the middle of a character.

use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use idevice::{IdeviceError, IdeviceService, RsdService, pcapd::PcapdClient};

use super::{
    Direction, Packet, Received, Source,
    pcapng::{LINKTYPE_ETHERNET, LINKTYPE_RAW, LINKTYPE_USER0},
};
use crate::Link;

/// How long the device gets to start the service.
const TIMEOUT: Duration = Duration::from_secs(30);
/// A message holds one packet: anything larger is not a message.
const MAX_MESSAGE: usize = 16 << 20;

/// The fixed part of a packet's header, which `header_length` can make longer.
const HEADER: usize = 95;
/// The kernel keeps this much of a process's name.
const NAME: usize = 16;

// Interface types (net/if_types.h) whose packets start with an Ethernet header.
const IFT_ETHER: u8 = 0x06;
const IFT_L2VLAN: u8 = 0x87;
const IFT_IEEE8023ADLAG: u8 = 0x88;
const IFT_BRIDGE: u8 = 0xD1;

/// A running capture of the device's network.
pub struct NetworkPackets {
    client: PcapdClient,
    process: Option<String>,
}

impl Link {
    /// Starts capturing the packets of every network interface, or those of `process` (the
    /// name of an executable) only.
    pub async fn network_packets(&mut self, process: Option<String>) -> Result<NetworkPackets> {
        let connect = async {
            match self {
                Link::Usb(provider) => PcapdClient::connect(provider).await,
                Link::Wifi { handle, handshake } => {
                    PcapdClient::connect_rsd(handle, handshake).await
                }
            }
        };
        let client = tokio::time::timeout(TIMEOUT, connect)
            .await
            .unwrap_or(Err(IdeviceError::Timeout))
            .map_err(refused)?;
        Ok(NetworkPackets { client, process })
    }
}

/// iOS 27.3 lists the service in the tunnel over Wi-Fi, then refuses to start it.
fn refused(error: IdeviceError) -> anyhow::Error {
    if error.to_string().contains("ServiceProhibited") {
        return anyhow::Error::new(error).context(
            "iOS refuses to capture packets over Wi-Fi. Plug the device in, and pass --usb",
        );
    }
    anyhow::Error::new(error).context("can't start the device's packet capture service")
}

impl Source for NetworkPackets {
    async fn next(&mut self) -> Result<Received> {
        let length = self.client.idevice.read_raw(4).await?;
        let length = u32::from_be_bytes(length[..].try_into()?) as usize;
        if length > MAX_MESSAGE {
            bail!("the device sent a message of {length} bytes instead of a packet");
        }
        let message = self.client.idevice.read_raw(length).await?;
        let Ok(plist::Value::Data(message)) = plist::from_bytes(&message) else {
            return Ok(Received::Unreadable);
        };
        let Some(captured) = Captured::parse(&message) else {
            return Ok(Received::Unreadable);
        };
        Ok(match &self.process {
            Some(process) if !captured.is_of(process) => Received::Filtered,
            _ => Received::Packet(captured.packet()),
        })
    }
}

/// A packet as pcapd describes it.
struct Captured<'a> {
    interface_type: u8,
    interface: String,
    io: u8,
    /// Length of what comes before the network layer's packet in `data`.
    prefix: usize,
    /// The process whose socket it is, and the one it works for: a download in the background
    /// is made by nsurlsessiond for an app.
    process: Process<'a>,
    effective: Process<'a>,
    /// Microseconds since the Unix epoch.
    time: u64,
    data: &'a [u8],
}

#[derive(PartialEq, Eq)]
struct Process<'a> {
    pid: i32,
    name: &'a [u8],
}

impl Process<'_> {
    fn is(&self, executable: &str) -> bool {
        let name = executable.as_bytes();
        !name.is_empty() && self.name == &name[..name.len().min(NAME)]
    }

    /// `Hello[512]`, or None for the kernel's own packets, which have no name.
    fn describe(&self) -> Option<String> {
        let name = String::from_utf8_lossy(self.name);
        (!name.is_empty()).then(|| format!("{name}[{}]", self.pid))
    }
}

impl<'a> Captured<'a> {
    fn parse(message: &'a [u8]) -> Option<Self> {
        let header = message.get(..HEADER)?;
        let bytes = |at: usize| -> [u8; 4] { header[at..at + 4].try_into().expect("4 bytes") };
        let number = |at| u32::from_be_bytes(bytes(at));
        let text = |at: usize, length: usize| {
            let field = &header[at..at + length];
            &field[..field.iter().position(|b| *b == 0).unwrap_or(length)]
        };
        // Unlike the rest, process IDs are little-endian.
        let process = |pid, name| Process {
            pid: i32::from_le_bytes(bytes(pid)),
            name: text(name, NAME + 1),
        };

        let start = number(0) as usize;
        let end = start.checked_add(number(5) as usize)?;
        if start < HEADER {
            return None;
        }
        // The unit is apart: `en` and 0.
        let mut interface = String::from_utf8_lossy(text(25, 16)).into_owned();
        if !interface.ends_with(|c: char| c.is_ascii_digit()) {
            interface += &u16::from_be_bytes([header[10], header[11]]).to_string();
        }
        Some(Self {
            interface_type: header[9],
            interface,
            io: header[12],
            prefix: number(17) as usize,
            process: process(41, 45),
            effective: process(66, 70),
            time: match number(87) {
                0 => now(),
                seconds => u64::from(seconds) * 1_000_000 + u64::from(number(91)),
            },
            data: message.get(start..end)?,
        })
    }

    fn is_of(&self, executable: &str) -> bool {
        self.process.is(executable) || self.effective.is(executable)
    }

    fn packet(&self) -> Packet {
        let (link_type, data) = self.link();
        Packet {
            interface: self.interface.clone(),
            link_type,
            time: self.time,
            direction: match self.io {
                0x01 => Some(Direction::Out),
                0x10 => Some(Direction::In),
                _ => None,
            },
            comment: self.comment(),
            data: data.to_vec(),
        }
    }

    /// `Hello[512]`, or `nsurlsessiond[98] for Hello[512]`.
    fn comment(&self) -> Option<String> {
        let process = self.process.describe();
        let effective = self
            .effective
            .describe()
            .filter(|_| self.effective != self.process);
        match (process, effective) {
            (Some(process), Some(effective)) => Some(format!("{process} for {effective}")),
            (process, effective) => process.or(effective),
        }
    }

    /// What the data starts with, and the data from there.
    ///
    /// The kernel (bsd/net/pktap.c) gives Ethernet interfaces, Wi-Fi among them, their
    /// Ethernet header. Cellular interfaces, tunnels and the loopback have 4 bytes that say
    /// the protocol: they are left out, the IP packet says it too.
    fn link(&self) -> (u16, &'a [u8]) {
        let ethernet = matches!(
            self.interface_type,
            IFT_ETHER | IFT_L2VLAN | IFT_IEEE8023ADLAG | IFT_BRIDGE
        );
        if ethernet && self.prefix > 0 {
            return (LINKTYPE_ETHERNET, self.data);
        }
        match self.data.get(self.prefix..).filter(|data| is_ip(data)) {
            Some(data) => (LINKTYPE_RAW, data),
            None if ethernet => (LINKTYPE_ETHERNET, self.data),
            None => (LINKTYPE_USER0, self.data),
        }
    }
}

/// Whether `data` starts as an IPv4 or IPv6 header does.
fn is_ip(data: &[u8]) -> bool {
    matches!(data.first(), Some(0x45..=0x4F | 0x60..=0x6F))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_micros() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{
        Counts, End, Limits,
        pcapng::tests::{Block, read},
        record,
    };

    #[test]
    fn a_refusal_over_wifi_says_to_use_the_cable() {
        let prohibited = refused(IdeviceError::UnknownErrorType("ServiceProhibited".into()));
        assert!(prohibited.to_string().contains("--usb"), "{prohibited}");
        let other = refused(IdeviceError::Timeout);
        assert!(!other.to_string().contains("Wi-Fi"), "{other}");
    }
    use idevice::Idevice;
    use tokio::io::AsyncWriteExt;

    const IFT_OTHER: u8 = 0x01;
    const IFT_LOOP: u8 = 0x18;
    const IFT_CELLULAR: u8 = 0xFF;

    /// The start of an IPv4 and of an IPv6 packet, from documentation addresses.
    const IPV4: &[u8] = &[
        0x45, 0, 0, 20, 0, 0, 0, 0, 64, 6, 0, 0, 192, 0, 2, 1, 192, 0, 2, 2,
    ];
    const IPV6: &[u8] = &[0x60, 0, 0, 0, 0, 0, 59, 64, 0x20, 0x01, 0x0D, 0xB8];

    struct Sent<'a> {
        interface: (&'a str, u16, u8),
        io: u8,
        prefix: &'a [u8],
        process: (i32, &'a [u8]),
        effective: (i32, &'a [u8]),
        payload: &'a [u8],
    }

    const WIFI: Sent = Sent {
        interface: ("en", 0, IFT_ETHER),
        io: 0x01,
        prefix: &[2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 2, 8, 0],
        process: (512, b"Hello"),
        effective: (512, b"Hello"),
        payload: IPV4,
    };

    fn padded(text: &[u8], length: usize) -> Vec<u8> {
        let mut field = text.to_vec();
        field.resize(length, 0);
        field
    }

    impl Sent<'_> {
        fn message(&self) -> Vec<u8> {
            let data = [self.prefix, self.payload].concat();
            let (name, unit, kind) = self.interface;
            // A header longer than what is known of it.
            let mut message = (HEADER as u32 + 5).to_be_bytes().to_vec();
            message.push(2);
            message.extend((data.len() as u32).to_be_bytes());
            message.push(kind);
            message.extend(unit.to_be_bytes());
            message.push(self.io);
            message.extend(2u32.to_be_bytes());
            message.extend((self.prefix.len() as u32).to_be_bytes());
            message.extend(0u32.to_be_bytes());
            message.extend(padded(name.as_bytes(), 16));
            message.extend(self.process.0.to_le_bytes());
            message.extend(padded(self.process.1, 17));
            message.extend(0u32.to_be_bytes());
            message.extend(self.effective.0.to_le_bytes());
            message.extend(padded(self.effective.1, 17));
            message.extend(1_800_000_000u32.to_be_bytes());
            message.extend(250_000u32.to_be_bytes());
            assert_eq!(message.len(), HEADER);
            message.extend([0xEE; 5]);
            message.extend(data);
            message
        }

        fn packet(&self) -> Packet {
            Captured::parse(&self.message()).unwrap().packet()
        }
    }

    #[test]
    fn a_wifi_packet_keeps_its_ethernet_header() {
        assert_eq!(
            WIFI.packet(),
            Packet {
                interface: "en0".into(),
                link_type: LINKTYPE_ETHERNET,
                time: 1_800_000_000_250_000,
                direction: Some(Direction::Out),
                comment: Some("Hello[512]".into()),
                data: [WIFI.prefix, IPV4].concat(),
            }
        );
    }

    #[test]
    fn other_interfaces_give_ip_packets() {
        for (interface, prefix) in [
            (("pdp_ip", 0, IFT_CELLULAR), &[2, 0, 0, 0][..]),
            (("utun", 3, IFT_OTHER), &[30, 0, 0, 0]),
            (("ipsec", 1, IFT_OTHER), &[2, 0, 0, 0]),
            (("lo", 0, IFT_LOOP), &[2, 0, 0, 0]),
            // Without a prefix, even on Wi-Fi.
            (("pdp_ip", 1, IFT_CELLULAR), &[]),
            (("en", 0, IFT_ETHER), &[]),
        ] {
            for payload in [IPV4, IPV6] {
                let packet = Sent {
                    interface,
                    prefix,
                    payload,
                    ..WIFI
                }
                .packet();
                assert_eq!(packet.link_type, LINKTYPE_RAW, "{interface:?}");
                assert_eq!(packet.data, payload, "{interface:?}");
                assert_eq!(packet.interface, format!("{}{}", interface.0, interface.1));
            }
        }
    }

    #[test]
    fn what_is_not_ip_is_kept_as_it_is() {
        let packet = Sent {
            interface: ("xyz", 0, IFT_OTHER),
            prefix: &[0, 0, 0, 0],
            payload: &[1, 2, 3],
            ..WIFI
        }
        .packet();
        assert_eq!(packet.link_type, LINKTYPE_USER0);
        assert_eq!(packet.data, [0, 0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn a_whole_interface_name_gets_no_second_number() {
        let interface = ("en2", 2, IFT_ETHER);
        assert_eq!(Sent { interface, ..WIFI }.packet().interface, "en2");
    }

    #[test]
    fn the_comment_names_both_processes() {
        let comment = |process, effective| {
            Sent {
                process,
                effective,
                ..WIFI
            }
            .packet()
            .comment
        };
        let none = (-1, &b""[..]);
        assert_eq!(
            comment((98, b"nsurlsessiond"), (512, b"Hello")).unwrap(),
            "nsurlsessiond[98] for Hello[512]"
        );
        assert_eq!(comment((98, b"apsd"), none).unwrap(), "apsd[98]");
        assert_eq!(comment(none, (512, b"Hello")).unwrap(), "Hello[512]");
        assert_eq!(comment(none, none), None);
        // Cut by the kernel in the middle of the second "é".
        let name = "Previsions météo";
        let cut = &name.as_bytes()[..NAME];
        assert_eq!(
            comment((7, cut), none).unwrap(),
            "Previsions mét\u{FFFD}[7]"
        );
        assert!(Process { pid: 7, name: cut }.is(name));
    }

    #[test]
    fn the_direction_is_left_out_when_unknown() {
        let direction = |io| Sent { io, ..WIFI }.packet().direction;
        assert_eq!(direction(0x01), Some(Direction::Out));
        assert_eq!(direction(0x10), Some(Direction::In));
        assert_eq!(direction(0), None);
    }

    #[test]
    fn a_process_is_found_by_its_name_even_cut() {
        let is_of = |process, effective, name| {
            let sent = Sent {
                process: (1, process),
                effective: (2, effective),
                ..WIFI
            };
            Captured::parse(&sent.message()).unwrap().is_of(name)
        };
        assert!(is_of(b"Hello", b"", "Hello"));
        assert!(is_of(b"nsurlsessiond", b"Hello", "Hello"));
        assert!(is_of(b"AnAppWithALongNa", b"", "AnAppWithALongName"));
        assert!(!is_of(b"Hello", b"Hello", "Hell"));
        assert!(!is_of(b"Hello", b"Hello", "HelloWorld"));
        assert!(!is_of(b"", b"", "Hello"));
        assert!(!is_of(b"", b"", ""));
    }

    #[test]
    fn a_message_cut_short_is_refused() {
        let message = WIFI.message();
        for length in [0, HEADER - 1, HEADER, message.len() - 1] {
            assert!(Captured::parse(&message[..length]).is_none(), "{length}");
        }
        let mut short_header = message;
        short_header[3] = 10;
        assert!(Captured::parse(&short_header).is_none());
    }

    fn framed(value: &plist::Value) -> Vec<u8> {
        let mut body = Vec::new();
        value.to_writer_xml(&mut body).unwrap();
        [&(body.len() as u32).to_be_bytes()[..], &body].concat()
    }

    /// Records what a device that sends `stream`, then is unplugged, gives.
    async fn capture(stream: Vec<u8>, process: Option<&str>) -> (Vec<Block>, Counts, End) {
        let (mut device, computer) = tokio::io::duplex(1 << 16);
        device.write_all(&stream).await.unwrap();
        drop(device);
        let mut packets = NetworkPackets {
            client: PcapdClient::new(Idevice::new(Box::new(computer), "")),
            process: process.map(Into::into),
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
        (read(&file), counts, end)
    }

    #[tokio::test]
    async fn an_unplugged_device_leaves_a_valid_file_of_one_process() {
        let other = Sent {
            process: (98, b"apsd"),
            effective: (98, b"apsd"),
            ..WIFI
        };
        let mut stream = Vec::new();
        for message in [WIFI.message(), other.message(), WIFI.message()] {
            stream.extend(framed(&plist::Value::Data(message)));
        }
        stream.extend(framed(&plist::Value::String("?".into())));
        // Unplugged in the middle of a message.
        let last = framed(&plist::Value::Data(WIFI.message()));
        stream.extend(&last[..last.len() / 2]);

        let (blocks, counts, end) = capture(stream.clone(), Some("Hello")).await;
        assert!(matches!(end, End::Lost(_)));
        assert_eq!(
            (counts.written, counts.filtered, counts.unreadable),
            (2, 1, 1)
        );
        assert_eq!(blocks.len(), 4, "a section, an interface and 2 packets");
        for block in &blocks[2..] {
            assert!(
                matches!(block, Block::Packet { comment: Some(c), .. } if c == "Hello[512]"),
                "{block:?}"
            );
        }

        let (_, counts, _) = capture(stream, None).await;
        assert_eq!((counts.written, counts.filtered), (3, 0));
    }

    #[tokio::test]
    async fn an_absurd_length_ends_the_capture() {
        let (_, counts, end) = capture(vec![0xFF; 8], None).await;
        assert_eq!(counts.written, 0);
        assert!(matches!(end, End::Lost(error) if error.to_string().contains("instead of")));
    }
}
