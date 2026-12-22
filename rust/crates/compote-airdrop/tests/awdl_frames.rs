//! AWDL's frames as a radio hears and sends them, against bytes written by hand and a real
//! iPhone's.

mod air;

use air::{Random, SECOND, TU, Wire, address, announced, is_data, mac, packet};
use compote_airdrop::awdl::{Config, Event, Link};

/// A master beacon of 02:00:00:00:00:02 on channel 44: the least a peer has to say. Its next
/// slot begins in 20 TU, and it is in window 6 of the count: slot 1.
#[rustfmt::skip]
const BEACON: &[u8] = &[
    0xd0, 0x00, 0x00, 0x00,                         // action, duration 0
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff,             // to everyone
    0x02, 0x00, 0x00, 0x00, 0x00, 0x02,             // from
    0x00, 0x25, 0x00, 0xff, 0x94, 0x73,             // AWDL's BSSID
    0x10, 0x00,                                     // sequence 1
    0x7f, 0x00, 0x17, 0xf2, 0x08, 0x10, 0x03, 0x00, // vendor, Apple, AWDL 1.0, master beacon
    0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // sent, meant to be sent
    4, 33, 0,                                       // synchronization
    44, 20, 0, 44, 0, 16, 0, 110, 0, 0x00, 0x18, 16, 0, 16, 0, 0, 0, 3, 3, 3, 3,
    0x02, 0x00, 0x00, 0x00, 0x00, 0x02, 4, 0, 6, 0, 6, 0,
    18, 41, 0,                                      // channel sequence
    15, 3, 0, 3, 0xff, 0xff,
    44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128,
    44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128, 44, 128,
    0, 0, 0,
    24, 40, 0,                                      // election, second form
    0x02, 0x00, 0x00, 0x00, 0x00, 0x02,
    0x02, 0x00, 0x00, 0x00, 0x00, 0x02,
    7, 0, 0, 0, 0, 0, 0, 0, 0x0d, 0x02, 0, 0, 0x0d, 0x02, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0,
    21, 2, 0, 0x34, 2,                              // version 3.4, iOS
];

const PACKET: &[u8] = &[
    0x60, 0, 0, 0, 0, 2, 59, 64, // IPv6, 2 bytes, no next header
    0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0, 0, 2, // from fe80::ff:fe00:2
    0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0, 0, 1, // to fe80::ff:fe00:1
    b'h', b'i',
];

/// LLC and SNAP with Apple's OUI, then AWDL's header: sequence 7, IPv6.
const TO_IPV6: &[u8] = &[
    0xaa, 0xaa, 0x03, 0x00, 0x17, 0xf2, 0x08, 0x00, 0x03, 0x04, 7, 0, 0, 0, 0x86, 0xdd,
];

/// The 802.11 header of a data frame from 2 to 1.
fn header(control: [u8; 2]) -> Vec<u8> {
    let mut out = vec![control[0], control[1], 0, 0];
    out.extend([2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 2]);
    out.extend([0x00, 0x25, 0x00, 0xff, 0x94, 0x73, 0x20, 0x00]);
    out
}

fn subframe(from: u8, to: u8, packet: &[u8]) -> Vec<u8> {
    let mut out = vec![2, 0, 0, 0, 0, to, 2, 0, 0, 0, 0, from];
    out.extend(((TO_IPV6.len() + packet.len()) as u16).to_be_bytes());
    out.extend(TO_IPV6);
    out.extend(packet);
    out
}

fn link() -> (Wire, Link<Wire>) {
    with(Config::new(mac(1), "compote", 44))
}

fn with(config: Config) -> (Wire, Link<Wire>) {
    let wire = Wire::default();
    (wire.clone(), Link::new(wire, config, 0).unwrap())
}

fn hear(wire: &Wire, link: &mut Link<Wire>, at: u64, frame: &[u8]) -> Vec<Event> {
    wire.heard.borrow_mut().push_back((at, frame.to_vec()));
    link.poll(at).unwrap()
}

#[test]
fn a_master_beacon_makes_a_peer_and_gives_the_schedule() {
    let (wire, mut link) = link();
    let events = hear(&wire, &mut link, 5000, BEACON);
    assert_eq!(events, [Event::PeerJoined(mac(2))]);
    assert_eq!(link.master(), mac(2));
    // Slot 1, 44 TU in: said again by our own next beacon, 10 TU later.
    wire.sent.borrow_mut().clear();
    let mut now = 5000;
    while wire.sent.borrow().is_empty() {
        now = link.wake_at(now).max(now + 1);
        link.poll(now).unwrap();
    }
    let ours = announced(&wire.sent.borrow()[0]).unwrap();
    let expected = 64 + 44 + (now - 5000) / TU;
    assert!(ours.abs_diff(expected) <= 1, "{ours}, not {expected}");
}

#[test]
fn a_beacon_is_written_as_specified() {
    let (wire, mut link) = link();
    let mut now = 0;
    let beacon = loop {
        assert!(now < SECOND, "no beacon");
        link.poll(now).unwrap();
        // The master beacon, in the middle of a slot.
        if let Some(b) = wire.sent.borrow().iter().find(|b| b[30] == 3) {
            break b.clone();
        }
        now = link.wake_at(now).max(now + 1);
    };
    assert_eq!(
        beacon[..22],
        *b"\xd0\0\0\0\xff\xff\xff\xff\xff\xff\x02\0\0\0\0\x01\0\x25\0\xff\x94\x73"
    );
    assert_eq!(beacon[24..32], [127, 0x00, 0x17, 0xf2, 8, 0x10, 3, 0]);
    let mut rest = &beacon[40..];
    let mut fields = Vec::new();
    while let [kind, low, high, value @ ..] = rest {
        let (value, after) = value.split_at(usize::from(*low) + 256 * usize::from(*high));
        fields.push((*kind, value));
        rest = after;
    }
    assert!(rest.is_empty());
    let kinds: Vec<u8> = fields.iter().map(|f| f.0).collect();
    assert_eq!(kinds, [4, 5, 18, 24, 6, 16, 12, 21]);
    let get = |kind| fields.iter().find(|f| f.0 == kind).unwrap().1;
    assert_eq!(get(4).len(), 73);
    assert_eq!(get(4)[21..29], [2, 0, 0, 0, 0, 1, 4, 0]);
    assert_eq!(
        get(5),
        [
            0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 60, 0, 0, 0, 60, 0, 0, 0, 0, 0
        ]
    );
    assert_eq!(get(18)[..8], [15, 3, 0, 3, 0xff, 0xff, 44, 128]);
    assert_eq!(get(18).len(), 41);
    assert_eq!(get(24)[..12], [2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 1]);
    assert_eq!(
        get(24)[12..28],
        [0, 0, 0, 0, 0, 0, 0, 0, 60, 0, 0, 0, 60, 0, 0, 0]
    );
    assert_eq!(get(24).len(), 40);
    assert_eq!(get(6), [0; 9]);
    assert_eq!(get(16), b"\x03\x07compote\xc0\x0c");
    assert_eq!(get(12), b"\x24\x8fX0\0\x02\0\x02\0\0\0\0\x01\0\0");
    assert_eq!(get(21), [0x34, 1]);
}

#[test]
fn a_data_frame_gives_its_packet() {
    let (wire, mut link) = link();
    let data = [&header([0x08, 0])[..], TO_IPV6, PACKET].concat();
    // From someone who is not a peer yet: nothing.
    assert_eq!(hear(&wire, &mut link, 1000, &data), []);
    hear(&wire, &mut link, 5000, BEACON);
    let expected = [Event::Packet {
        from: mac(2),
        packet: PACKET.to_vec(),
    }];
    assert_eq!(hear(&wire, &mut link, 6000, &data), expected);
    // The same with a quality of service, as an iPhone sends them.
    let qos = [&header([0x88, 0])[..], &[0, 0], TO_IPV6, PACKET].concat();
    assert_eq!(hear(&wire, &mut link, 7000, &qos), expected);
}

#[test]
fn an_aggregate_gives_each_of_its_packets() {
    let (wire, mut link) = link();
    hear(&wire, &mut link, 5000, BEACON);
    let one = Event::Packet {
        from: mac(2),
        packet: PACKET.to_vec(),
    };
    // A subframe is 14 + 16 + 42 bytes: no padding. With a byte more, 3 are needed.
    let mut longer = PACKET.to_vec();
    longer[5] = 3;
    longer.push(b'!');
    let two = Event::Packet {
        from: mac(2),
        packet: longer.clone(),
    };
    let frame = [
        &header([0x88, 0])[..],
        &[0x80, 0],
        &subframe(2, 1, &longer),
        &[0; 3],
        &subframe(2, 1, PACKET),
    ]
    .concat();
    assert_eq!(hear(&wire, &mut link, 6000, &frame), [two, one.clone()]);
    assert_eq!(link.refused(), 0);

    // In someone else's name, for someone else, or too many of them.
    for (from, to) in [(3, 1), (2, 3)] {
        let frame = [
            &header([0x88, 0])[..],
            &[0x80, 0],
            &subframe(from, to, PACKET),
        ]
        .concat();
        assert_eq!(hear(&wire, &mut link, 7000, &frame), []);
    }
    let many = |n| {
        [
            &header([0x88, 0])[..],
            &[0x80, 0],
            &subframe(2, 1, PACKET).repeat(n),
        ]
        .concat()
    };
    assert_eq!(hear(&wire, &mut link, 8000, &many(16)), vec![one; 16]);
    let refused = link.refused();
    assert_eq!(hear(&wire, &mut link, 9000, &many(17)), []);
    assert_eq!(link.refused(), refused + 1);
}

/// Everything sent once `packets` were given to the link and a cycle has gone by.
fn sent_for(config: Config, packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let (wire, mut link) = with(config);
    hear(&wire, &mut link, 5000, BEACON);
    for packet in packets {
        link.send(5000, packet).unwrap();
    }
    let mut now = 5000;
    while now < SECOND {
        now = link.wake_at(now).max(now + 1);
        link.poll(now).unwrap();
    }
    let sent = wire.sent.borrow();
    sent.iter().filter(|f| is_data(f)).cloned().collect()
}

#[test]
fn a_data_frame_is_written_as_specified() {
    let hello = packet(1, address(2), b"hello");
    let sent = sent_for(
        Config::new(mac(1), "compote", 44),
        std::slice::from_ref(&hello),
    );
    let [frame] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_eq!(
        frame[..22],
        *b"\x08\0\0\0\x02\0\0\0\0\x02\x02\0\0\0\0\x01\0\x25\0\xff\x94\x73"
    );
    assert_eq!(frame[24..34], [0xaa, 0xaa, 3, 0, 0x17, 0xf2, 8, 0, 3, 4]);
    assert_eq!(frame[36..40], [0, 0, 0x86, 0xdd]);
    assert_eq!(frame[40..], hello);

    let all = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xfb];
    let sent = sent_for(
        Config::new(mac(1), "compote", 44),
        &[packet(1, all, b"mdns")],
    );
    assert_eq!(sent[0][4..10], [0x33, 0x33, 0, 0, 0, 0xfb]);
}

#[test]
fn an_aggregate_is_written_as_specified() {
    let packets = [
        packet(1, address(2), b"hello"),
        packet(1, address(2), b"again"),
    ];
    let mut config = Config::new(mac(1), "compote", 44);
    config.aggregate = true;
    let sent = sent_for(config, &packets);
    let [frame] = &sent[..] else {
        panic!("{} frames", sent.len())
    };
    assert_eq!(frame[..2], [0x88, 0]);
    assert_eq!(frame[24..26], [0x80, 0]);
    // 16 + 45 bytes; with the 14 of its header 75, so one byte of padding.
    assert_eq!(frame[26..40], [2, 0, 0, 0, 0, 2, 2, 0, 0, 0, 0, 1, 0, 61]);
    assert_eq!(frame[56..101], packets[0]);
    assert_eq!(frame[101], 0);
    assert_eq!(frame[102..116], [2, 0, 0, 0, 0, 2, 2, 0, 0, 0, 0, 1, 0, 61]);
    assert_eq!(frame[132..], packets[1]);
}

#[test]
fn what_is_not_awdls_is_left_alone_and_what_is_malformed_is_refused() {
    let (wire, mut link) = link();
    let acknowledgement = [0xd4, 0, 0, 0, 2, 0, 0, 0, 0, 1];
    let mut other_network = [&header([0x08, 0])[..], TO_IPV6, PACKET].concat();
    other_network[16] = 0x10;
    let mut encrypted = [&header([0x08, 0x40])[..], TO_IPV6, PACKET].concat();
    encrypted[24] = 0;
    for frame in [&acknowledgement[..], &other_network, &encrypted] {
        assert_eq!(hear(&wire, &mut link, 1000, frame), []);
    }
    assert_eq!(link.refused(), 0);

    // Where a field is, from the start of the frame, and what it may not be.
    let sync = 43;
    let sequence = sync + 33 + 3;
    let wrong = [
        ("the next slot further than a slot", sync + 1, 65),
        ("windows of another length", sync + 5, 17),
        ("another count of windows per slot", sync + 27, 5),
        ("15 slots", sequence, 14),
        ("an unknown encoding", sequence + 1, 2),
        ("a longer value than the frame", 41, 255),
    ];
    for (n, (what, at, value)) in wrong.into_iter().enumerate() {
        let mut frame = BEACON.to_vec();
        frame[at] = value;
        assert_eq!(hear(&wire, &mut link, 2000, &frame), [], "{what}");
        assert_eq!(link.refused(), n as u64 + 1, "{what}");
    }
    // One or two zeros at the end are allowed, and nothing else.
    let before = link.refused();
    hear(&wire, &mut link, 3000, &[BEACON, &[0, 1]].concat());
    assert_eq!(link.refused(), before + 1);
    let events = hear(&wire, &mut link, 3000, &[BEACON, &[0, 0]].concat());
    assert_eq!(events, [Event::PeerJoined(mac(2))]);
}

/// Frames cut, changed, grown and made up, 200 000 of them: nothing panics, the number of peers
/// stays bounded, and the link still works afterwards.
#[test]
fn no_frame_can_break_the_link() {
    let data = [&header([0x88, 0])[..], &[0, 0], TO_IPV6, PACKET].concat();
    let aggregate = [
        &header([0x88, 0])[..],
        &[0x80, 0],
        &subframe(2, 1, PACKET),
        &subframe(2, 1, PACKET),
    ]
    .concat();
    let mut models: Vec<Vec<u8>> = vec![BEACON.to_vec(), data, aggregate];
    models.extend(iphone().into_iter().step_by(40).map(|f| f.1));
    let mut random = Random(15);
    let (wire, mut link) = link();
    let mut now = 0;
    for _ in 0..200_000 {
        let mut frame = models[random.below(models.len() as u64) as usize].clone();
        for _ in 0..random.below(4) {
            let at = random.below(frame.len() as u64) as usize;
            match random.below(6) {
                0 => frame.truncate(at.max(1)),
                1 => frame[at] = 0xff,
                2 => frame[at] = 0,
                3 => frame.insert(at, random.next() as u8),
                _ => frame[at] = random.next() as u8,
            }
        }
        if random.below(50) == 0 {
            frame = (0..random.below(300))
                .map(|_| random.next() as u8)
                .collect();
        }
        now += random.below(3000);
        hear(&wire, &mut link, now, &frame);
        assert!(link.wake_at(now) >= now);
        assert!(link.peers().len() <= 32);
        let _ = link.send(now, &packet(1, address(2), b"x"));
        wire.sent.borrow_mut().clear();
    }
    assert!(link.refused() > 1000, "{}", link.refused());
    // Everyone leaves, and one comes back.
    now += 20 * SECOND;
    link.poll(now).unwrap();
    assert_eq!(link.peers(), []);
    assert_eq!(
        hear(&wire, &mut link, now, BEACON),
        [Event::PeerJoined(mac(2))]
    );
}

/// The frames of `iphone-ios26-ch44.pcap`, with the time of each.
fn iphone() -> Vec<(u64, Vec<u8>)> {
    capture(include_bytes!("captures/iphone-ios26-ch44.pcap"))
}

/// The frames of a pcap file with radiotap headers and times in microseconds.
fn capture(file: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
    let (mut frames, mut at) = (Vec::new(), 24);
    while at < file.len() {
        let time = u64::from(word(at)) * SECOND + u64::from(word(at + 4));
        let length = word(at + 8) as usize;
        let record = &file[at + 16..at + 16 + length];
        let radiotap = usize::from(u16::from_le_bytes([record[2], record[3]]));
        frames.push((time, record[radiotap..].to_vec()));
        at += 16 + length;
    }
    frames
}

/// The iPhone is the master of its capture. The link follows it, and stays within 3 TU of what
/// each beacon says.
fn follows(frames: &[(u64, Vec<u8>)], phone: u8, us: u8) -> (usize, usize, usize) {
    let (wire, mut link) = with(Config::new(mac(us), "compote", 44));
    let (mut joined, mut packets) = (0, 0);
    let (mut beacons, mut off) = (0, 0);
    for (at, frame) in frames {
        // Our beacons come at our own times; the last one tells our schedule.
        if frame[15] != phone {
            continue;
        }
        let mut now = link.wake_at(0);
        while now < *at {
            link.poll(now).unwrap();
            now = link.wake_at(now).max(now + 1);
        }
        if let (Some(theirs), true) = (announced(frame), joined > 0) {
            let ours = link.schedule(*at) / TU % 1024;
            let apart = (ours + 1024 - theirs) % 1024;
            beacons += 1;
            off += usize::from(apart.min(1024 - apart) > 3);
        }
        for event in hear(&wire, &mut link, *at, frame) {
            match event {
                Event::PeerJoined(who) => {
                    assert_eq!(who, mac(phone));
                    joined += 1;
                }
                Event::Packet { from, .. } => {
                    assert_eq!(from, mac(phone));
                    packets += 1;
                }
                Event::PeerLeft(_) => panic!("the iPhone was dropped"),
            }
        }
    }
    assert_eq!(joined, 1);
    assert_eq!(link.master(), mac(phone));
    assert_eq!(link.refused(), 0);
    (beacons, off, packets)
}

#[test]
fn a_real_iphone_is_read_and_followed() {
    let (beacons, off, packets) = follows(&iphone(), 1, 2);
    assert!(beacons > 300, "{beacons}");
    assert_eq!(off, 0, "of {beacons}");
    assert_eq!(packets, 40);
}

/// The whole captures of owly, which are too large for this repository: COMPOTE_AWDL_CAPTURES is
/// the directory they are in (`tests/captures` of owly).
#[test]
#[ignore = "needs owly's captures"]
fn the_whole_captures_are_read_and_followed() {
    let dir = std::env::var("COMPOTE_AWDL_CAPTURES").unwrap();
    for (name, phone, us) in [("discovery", 2, 3), ("receive", 1, 2), ("send", 3, 4)] {
        let file = std::fs::read(format!("{dir}/{name}-ios26.x-mt7925e-ch44-1.pcap")).unwrap();
        let (beacons, off, packets) = follows(&capture(&file), phone, us);
        println!("{name}: {beacons} beacons, {off} more than 3 TU off, {packets} packets");
        assert_eq!(off, 0, "{name}");
    }
}
