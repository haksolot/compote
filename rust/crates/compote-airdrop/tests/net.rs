//! AirDrop between two computers on a simulated air: found, and a file sent, with no radio, no
//! right of the system and no network interface. `near` moves the time.

mod air;
mod common;
mod near;

use std::{cell::RefCell, time::Duration};

use air::{Air, Random, address, mac};
use compote_airdrop::{Received, net::Finder};
use near::{
    HOST, Near, config, find, heard_raw, join, join_raw, noise, on_air, on_air_at, receive,
    send_film, send_raw, sender,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::Instant,
};

/// An air where 2 frames in 100 are lost, and clocks differ.
fn unkind(seed: u64) -> Near {
    let mut air = Air::of(seed);
    air.loss = 2;
    air.delay = 1000;
    RefCell::new(air)
}

/// Finds the only receiver and sends it a file. The port it was found on.
async fn find_and_send(air: &Near, port: u16) -> u16 {
    let into = tempfile::tempdir().unwrap();
    let desk = join(air, config(1), -80);
    let laptop = join(air, config(2), 80);
    let mut desk = receive(&desk, port, into.path());
    let film = noise(300_000);
    on_air(air, async {
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        assert_eq!(found.node, mac(1));
        assert_eq!(
            found.receiver.receiver_computer_name.as_deref(),
            Some("Desk")
        );
        send_film(&laptop, &sender, &found, film.clone())
            .await
            .unwrap();
        let (peer, _) = desk.asked.recv().await.unwrap();
        assert_eq!(peer, mac(2));
        loop {
            match desk.ended.recv().await.unwrap().unwrap() {
                Received::Nothing => {}
                Received::Files(paths) => {
                    assert_eq!(paths, [into.path().join("film.mov")]);
                    break;
                }
                Received::Links(links) => panic!("{links:?}"),
            }
        }
        assert!(std::fs::read(into.path().join("film.mov")).unwrap() == film);
        found.port
    })
    .await
}

/// Nothing but the records says that the receiver is on this port.
#[tokio::test(start_paused = true)]
async fn a_receiver_is_found_by_its_mdns_records_and_gets_a_file() {
    for seed in 0..5 {
        assert_eq!(
            find_and_send(&unkind(seed), 8771).await,
            8771,
            "seed {seed}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_receiver_is_found_on_port_8770_when_mdns_is_lost() {
    for seed in 0..5 {
        let air = unkind(seed);
        air.borrow_mut().lost = near::is_mdns;
        assert_eq!(find_and_send(&air, 8770).await, 8770, "seed {seed}");
    }
}

const EVERYONE: [u8; 16] = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xfb];

/// An IPv6 packet from node `from`, with the checksum of TCP (6) or UDP (17) put in its place.
fn packet(from: u8, to: [u8; 16], kind: u8, mut data: Vec<u8>) -> Vec<u8> {
    let at = if kind == 6 { 16 } else { 6 };
    let mut out = vec![0x60, 0, 0, 0];
    out.extend((data.len() as u16).to_be_bytes());
    out.extend([kind, 255]);
    out.extend(address(from));
    out.extend(to);
    if data.len() >= at + 2 {
        data[at..at + 2].fill(0);
        let padded = [&out[8..40], &data, &[0][..data.len() % 2]].concat();
        let words = padded
            .chunks(2)
            .map(|w| u32::from(u16::from_be_bytes([w[0], w[1]])));
        let mut sum = words.sum::<u32>() + u32::from(kind) + data.len() as u32;
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        data[at..at + 2].copy_from_slice(&(!sum as u16).to_be_bytes());
    }
    out.extend(data);
    out
}

fn mdns(from: u8, message: &[u8]) -> Vec<u8> {
    let length = (8 + message.len()) as u16;
    let mut udp = vec![0x14, 0xe9, 0x14, 0xe9];
    udp.extend(length.to_be_bytes());
    udp.extend([0, 0]);
    udp.extend(message);
    packet(from, EVERYONE, 17, udp)
}

/// A SYN with the options of an iPhone's, as in owly's captures (iOS 26).
fn syn(from: u8, port: u16, to: u16) -> Vec<u8> {
    let mut tcp = [port.to_be_bytes(), to.to_be_bytes()].concat();
    tcp.extend([1, 2, 3, 4, 0, 0, 0, 0, 0xb0, 0x02, 0xff, 0xff, 0, 0, 0, 0]);
    tcp.extend([
        2, 4, 5, 0xa0, 1, 3, 3, 6, 1, 1, 8, 10, 0x80, 0x7b, 0xdf, 0x1c,
    ]);
    tcp.extend([0, 0, 0, 0, 4, 2, 0, 0]);
    packet(from, address(1), 6, tcp)
}

/// The segments among these packets with SYN and ACK, from their TCP header on.
fn answers(packets: &[Vec<u8>]) -> Vec<&[u8]> {
    let tcp = packets.iter().filter(|p| p[6] == 6).map(|p| &p[40..]);
    tcp.filter(|t| t[13] & 0x12 == 0x12).collect()
}

const ASK: &[u8] = b"\0\0\0\0\0\x01\0\0\0\0\0\0\x08_airdrop\x04_tcp\x05local\0\0\x0c\0\x01";

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

/// Losses, clocks that differ, and only 5 slots of 16 in common.
#[tokio::test(start_paused = true)]
async fn a_file_passes_where_few_slots_are_shared() {
    let mut air = Air::of(3);
    air.loss = 5;
    air.delay = 1000;
    let air = RefCell::new(air);
    let into = tempfile::tempdir().unwrap();
    let mut slots = config(1);
    slots.slots = 0x01ff;
    let desk = join(&air, slots, -80);
    let mut slots = config(2);
    slots.slots = 0xfff0;
    let laptop = join(&air, slots, 80);
    let _desk = receive(&desk, 8770, into.path());
    on_air(&air, async {
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        send_film(&laptop, &sender, &found, noise(200_000))
            .await
            .unwrap();
    })
    .await;
    assert_eq!(
        std::fs::read(into.path().join("film.mov")).unwrap(),
        noise(200_000)
    );
}

/// Both ends give up in bounded time, and no part of the file stays.
#[tokio::test(start_paused = true)]
async fn a_sender_that_leaves_in_the_middle_of_a_file_leaves_nothing() {
    let air = unkind(4);
    let into = tempfile::tempdir().unwrap();
    let desk = join(&air, config(1), 0);
    let laptop = join(&air, config(2), 0);
    let mut desk = receive(&desk, 8770, into.path());
    on_air(&air, async {
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        let send = send_film(&laptop, &sender, &found, noise(20_000_000));
        let leave = async {
            desk.asked.recv().await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
            // Neither hears the other any more.
            air.borrow_mut().apart.push((0, 1));
            Instant::now()
        };
        let (sent, left) = tokio::join!(send, leave);
        sent.unwrap_err();
        while desk.ended.recv().await.unwrap().is_ok() {}
        assert!(
            left.elapsed() < Duration::from_secs(40),
            "{:?}",
            left.elapsed()
        );
    })
    .await;
    assert!(common::is_empty(into.path()));
}

#[tokio::test(start_paused = true)]
async fn a_file_arrives_although_the_master_vanishes() {
    let air = unkind(5);
    let into = tempfile::tempdir().unwrap();
    let desk = join(&air, config(1), -60);
    let laptop = join(&air, config(2), 60);
    let mut master = config(3);
    master.metric = 500;
    let master = join_raw(&air, master, 0);
    let mut desk = receive(&desk, 8770, into.path());
    on_air(&air, async {
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        let send = send_film(&laptop, &sender, &found, noise(6_000_000));
        let vanish = async {
            desk.asked.recv().await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
            air.borrow_mut().stations[master].on = false;
        };
        let (sent, ()) = tokio::join!(send, vanish);
        sent.unwrap();
    })
    .await;
    assert!(std::fs::read(into.path().join("film.mov")).unwrap() == noise(6_000_000));
}

/// What a receiver announces, read by hand, and that it is asked for and withdrawn.
#[tokio::test(start_paused = true)]
async fn a_receiver_announces_its_service_and_nothing_of_the_computer() {
    let air = RefCell::new(Air::of(6));
    let desk = join(&air, config(1), 0);
    let other = join(&air, config(2), 0);
    assert_ne!(desk.id(), other.id());
    let raw = join_raw(&air, config(3), 0);
    on_air(&air, async {
        let listener = desk.listen(8771).unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        let id = desk.id();
        assert!(
            id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "{id}"
        );
        let name = [b"\x0c", id.as_bytes(), b"\x08_airdrop\x04_tcp\x05local\0"].concat();
        let host = [b"\x0c", id.as_bytes(), b"\x05local\0"].concat();
        let heard = heard_raw(&air, raw);
        let said = &heard.iter().find(|p| p[6] == 17).unwrap()[48..];
        let expected = [
            b"\0\0\x84\0\0\0\0\x04\0\0\0\0\x08_airdrop\x04_tcp\x05local\0",
            &b"\0\x0c\0\x01\0\0\x11\x94\0\x22"[..],
            &name,
            &name,
            b"\0\x21\x80\x01\0\0\0\x78\0\x1a\0\0\0\0\x22\x43",
            &host,
            &name,
            b"\0\x10\x80\x01\0\0\x11\x94\0\x0a\x09flags=137",
            &host,
            b"\0\x1c\x80\x01\0\0\0\x78\0\x10",
            &address(1),
        ]
        .concat();
        assert_eq!(said, expected);

        // Long after a burst, a question is answered at once.
        send_raw(&air, 2, &mdns(3, ASK));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(heard_raw(&air, raw).iter().any(|p| p[48..] == expected));

        drop(listener);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let heard = heard_raw(&air, raw);
        let gone = [&name[..], b"\0\x21\x80\x01\0\0\0\0"].concat();
        assert!(heard.iter().any(|p| contains(p, &gone)));
    })
    .await;
    let log = &air.borrow().log;
    // The raw node says it, for it is only the link.
    let ours = log.iter().filter(|s| s.by < 2);
    assert!(ours.clone().count() > 20);
    assert!(ours.clone().all(|s| !contains(&s.frame, HOST.as_bytes())));
}

/// An iPhone's SYN is answered with what it takes: segments of 1440 bytes, wide windows, and
/// selective acknowledgements.
#[tokio::test(start_paused = true)]
async fn an_iphones_syn_is_answered() {
    let air = RefCell::new(Air::of(7));
    let desk = join(&air, config(1), 0);
    let raw = join_raw(&air, config(2), 0);
    on_air(&air, async {
        let _listener = desk.listen(8770).unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        send_raw(&air, raw, &syn(2, 50000, 8770));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let heard = heard_raw(&air, raw);
        let options = &answers(&heard)[0][20..];
        assert!(contains(options, &[2, 4, 5, 0xa0]), "{options:?}");
        assert!(
            contains(options, &[4, 2]) && contains(options, &[3, 3]),
            "{options:?}"
        );
    })
    .await;
}

/// 4 connections at a time from a node, and those that stay half open make room again.
#[tokio::test(start_paused = true)]
async fn a_flood_of_connections_is_bounded_and_a_file_still_passes() {
    let air = RefCell::new(Air::of(8));
    let into = tempfile::tempdir().unwrap();
    let desk = join(&air, config(1), 0);
    let laptop = join(&air, config(2), 0);
    let raw = join_raw(&air, config(3), 0);
    let _desk = receive(&desk, 8770, into.path());
    on_air(&air, async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut ports = std::collections::HashSet::new();
        for n in 0..2000u16 {
            send_raw(&air, raw, &syn(3, 10_000 + n, 8770));
            if n % 40 == 39 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        for tcp in answers(&heard_raw(&air, raw)) {
            ports.insert([tcp[2], tcp[3]]);
        }
        assert!(
            (1..=4).contains(&ports.len()),
            "{} connections",
            ports.len()
        );
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        send_film(&laptop, &sender, &found, noise(100_000))
            .await
            .unwrap();
    })
    .await;
}

/// Broken records, names that point at themselves, counts of what is not there, and segments of
/// chance on ports that are open: nothing panics, and a file still passes.
#[tokio::test(start_paused = true)]
async fn what_is_malformed_is_dropped() {
    let air = RefCell::new(Air::of(9));
    air.borrow_mut().logs = false;
    let into = tempfile::tempdir().unwrap();
    let desk = join(&air, config(1), 0);
    let laptop = join(&air, config(2), 0);
    let raw = join_raw(&air, config(3), 0);
    let _desk = receive(&desk, 8770, into.path());
    on_air(&air, async {
        let sender = sender(&laptop);
        // It listens to the records.
        let mut finder = Finder::new(laptop.clone(), sender.clone());
        let found = finder.next().await.unwrap();
        let record = |name: &[u8], kind: u8, data: &[u8]| {
            let mut out = b"\0\0\x84\0\0\0\0\x01\0\0\0\0".to_vec();
            out.extend(name);
            out.extend([0, kind, 0, 1, 0, 0, 0, 120, 0, data.len() as u8]);
            out.extend(data);
            out
        };
        let service = b"\x08_airdrop\x04_tcp\x05local\0";
        let good = record(
            &[b"\x01x", &service[..]].concat(),
            33,
            b"\0\0\0\0\x22\x42\x01h\0",
        );
        let bad = [
            // A pointer to itself, two that point at each other, one forward, one past the end.
            record(b"\xc0\x0c", 12, b"\0"),
            record(b"\xc0\x0e\xc0\x0c", 12, b"\0"),
            record(b"\xc0\x20", 12, b"\0"),
            record(b"\xff\xff", 12, b"\0"),
            record(
                &b"\x3faaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".repeat(9),
                12,
                b"\0",
            ),
            [&good[..6], &[0xff; 6], &good[12..]].concat(),
            b"\0\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff".to_vec(),
        ];
        for message in &bad {
            send_raw(&air, raw, &mdns(3, message));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut random = Random(1);
        for round in 0..1500 {
            for _ in 0..10 {
                let mut message = good.clone();
                for _ in 0..1 + random.below(4) {
                    let at = random.below(message.len() as u64) as usize;
                    message[at] = random.next() as u8;
                }
                message.truncate(random.below(message.len() as u64 + 1) as usize);
                send_raw(&air, raw, &mdns(3, &message));
                // From few ports, so that some reach a connection.
                let length = 20 + random.below(60) as usize;
                let mut tcp: Vec<u8> = (0..length).map(|_| random.next() as u8).collect();
                tcp[..4].copy_from_slice(&[0x27, random.below(4) as u8, 0x22, 0x42]);
                tcp[12] = (5 + random.below(6) as u8) << 4;
                if random.below(3) > 0 {
                    tcp[13] = [0x02, 0x10, 0x11, 0x18, 0x04][random.below(5) as usize];
                }
                let to = 1 + random.below(2) as u8;
                send_raw(&air, raw, &packet(3, address(to), 6, tcp));
            }
            if round % 2 == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        send_film(&laptop, &sender, &found, noise(100_000))
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn connections_end_with_the_network() {
    let air = RefCell::new(Air::of(10));
    let desk = join(&air, config(1), 0);
    let laptop = join(&air, config(2), 0);
    let listener = desk.listen(8770).unwrap();
    let mut stream = on_air(&air, async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(laptop.connect(mac(9), 8770).await.is_err());
        // Nobody listens there.
        assert!(laptop.connect(mac(1), 8772).await.is_err());
        let (stream, taken) = tokio::join!(laptop.connect(mac(1), 8770), listener.accept());
        taken.unwrap();
        stream.unwrap()
    })
    .await;
    air.borrow_mut().stations.clear();
    let mut buffer = [0; 10];
    // The other end closed before, or the network did: it ends, whichever it is.
    let _ = stream.read(&mut buffer).await;
    assert!(laptop.connect(mac(1), 8770).await.is_err());
    assert!(listener.accept().await.is_err());
}

/// The time in seconds that TCP alone takes for `size` bytes. No other thread has a part in it,
/// so it is the same each time.
async fn time_of(loss: u64, size: usize) -> f64 {
    let mut air = Air::of(11);
    air.loss = loss;
    air.logs = false;
    let air = RefCell::new(air);
    let desk = join(&air, config(1), -20);
    let laptop = join(&air, config(2), 20);
    let listener = desk.listen(8770).unwrap();
    on_air(&air, async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let (to, from) = tokio::join!(laptop.connect(mac(1), 8770), listener.accept());
        let (mut to, (_, mut from)) = (to.unwrap(), from.unwrap());
        let start = Instant::now();
        let data = noise(size);
        let write = async {
            to.write_all(&data).await.unwrap();
            to.shutdown().await.unwrap();
        };
        let mut got = Vec::new();
        let (_, read) = tokio::join!(write, from.read_to_end(&mut got));
        read.unwrap();
        assert!(got == data);
        start.elapsed().as_secs_f64()
    })
    .await
}

/// smoltcp alone takes for ever: see `net/recovery.rs`.
#[tokio::test(start_paused = true)]
async fn tcp_keeps_its_rate_when_segments_are_lost() {
    for (loss, least) in [(0, 2.2), (1, 2.0), (5, 0.6)] {
        let rate = 5.0 / time_of(loss, 5_000_000).await;
        println!("TCP, {loss} % lost: {rate:.2} MB/s");
        assert!(rate > least, "{loss} % lost: {rate} MB/s");
    }
}

/// The rate that `--nocapture` prints is the air's: the threads that make and unpack the
/// archive get enough real time to keep up. In a debug build, 1 ms is.
#[tokio::test(start_paused = true)]
async fn a_file_of_50_mb_arrives_although_frames_are_lost() {
    let mut air = Air::of(11);
    air.loss = 1;
    air.logs = false;
    let air = RefCell::new(air);
    let into = tempfile::tempdir().unwrap();
    let desk = join(&air, config(1), -20);
    let laptop = join(&air, config(2), 20);
    let _desk = receive(&desk, 8770, into.path());
    let film = noise(50_000_000);
    on_air_at(&air, Duration::from_millis(1), async {
        let sender = sender(&laptop);
        let found = find(&laptop, &sender).await;
        let start = Instant::now();
        send_film(&laptop, &sender, &found, film.clone())
            .await
            .unwrap();
        let time = start.elapsed().as_secs_f64();
        println!(
            "AirDrop, 1 % lost: 50 MB in {time:.1} s, {:.2} MB/s",
            50.0 / time
        );
    })
    .await;
    assert!(std::fs::read(into.path().join("film.mov")).unwrap() == film);
}

/// A packet counts only if its source is the node that sent it.
#[tokio::test(start_paused = true)]
async fn a_node_does_not_speak_for_another() {
    let air = RefCell::new(Air::of(12));
    let desk = join(&air, config(1), 0);
    let two = join_raw(&air, config(2), 0);
    let three = join_raw(&air, config(3), 0);
    on_air(&air, async {
        let _listener = desk.listen(8770).unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        send_raw(&air, three, &syn(2, 50000, 8770));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(answers(&heard_raw(&air, two)).is_empty());
        send_raw(&air, two, &syn(2, 50000, 8770));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!answers(&heard_raw(&air, two)).is_empty());
    })
    .await;
}
