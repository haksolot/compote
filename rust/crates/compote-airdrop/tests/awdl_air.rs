//! AWDL between several nodes on a simulated air (`air`): one master, one schedule, packets only
//! in shared slots, and what happens when nodes come, leave, vanish or lie.

mod air;

use air::{Air, SECOND, TU, address, announced, is_data, mac, packet};
use compote_airdrop::awdl::{Config, Event, SendError};

const SEEDS: std::ops::Range<u64> = 0..10;
const EVERYONE: [u8; 16] = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xfb];

fn config(n: u8) -> Config {
    Config::new(mac(n), "compote", 44)
}

/// An unkind air: a tenth of the frames lost, up to 1 TU late, clocks up to 200 ppm apart.
fn three(seed: u64) -> Air {
    let mut air = Air::new(seed);
    air.loss = 10;
    air.delay = 1000;
    for (n, ppm) in [(1, -100), (2, 100), (3, 40)] {
        air.join(config(n), ppm);
        air.run_for(300_000);
    }
    air
}

/// The furthest the others' beacons were from the schedule of `master` since `from`, in TU. Each
/// is compared with the master's last beacon, both at the time they were sent.
fn furthest(air: &Air, master: usize, from: u64) -> u64 {
    let (mut last, mut worst, mut seen) = (None, 0, 0);
    for sent in air.log.iter().filter(|s| s.at >= from) {
        let Some(tu) = announced(&sent.frame) else {
            continue;
        };
        if sent.by == master {
            last = Some((sent.at, tu));
        } else if let Some((at, theirs)) = last {
            let expected = theirs + (sent.at - at) / TU;
            let apart = (tu + 2048 - expected % 1024) % 1024;
            worst = worst.max(apart.min(1024 - apart));
            seen += 1;
        }
    }
    assert!(seen > 50, "only {seen} beacons");
    worst
}

fn received(air: &Air, by: usize) -> Vec<&[u8]> {
    let events = air.stations[by].events.iter();
    let packets = events.filter_map(|(_, e)| match e {
        Event::Packet { packet, .. } => Some(&packet[..]),
        _ => None,
    });
    packets.collect()
}

#[test]
fn three_nodes_elect_one_master_and_keep_its_schedule() {
    for seed in SEEDS {
        let mut air = three(seed);
        air.run_for(3 * SECOND);
        // The same metric for all: the highest address.
        assert_eq!(air.masters(), [mac(3); 3], "seed {seed}");
        let from = air.now;
        air.run_for(60 * SECOND);
        assert_eq!(air.masters(), [mac(3); 3], "seed {seed}");
        let worst = furthest(&air, 2, from);
        assert!(worst <= 3, "seed {seed}: {worst} TU");
    }
}

#[test]
fn a_higher_metric_beats_a_higher_address() {
    let mut air = Air::new(1);
    for n in 1..=3 {
        let mut config = config(n);
        config.metric = if n == 1 { 61 } else { 60 };
        air.join(config, 0);
    }
    air.run_for(2 * SECOND);
    assert_eq!(air.masters(), [mac(1); 3]);
}

#[test]
fn packets_go_only_in_the_slots_both_ends_serve() {
    // Slots 0 to 7, 4 to 11, and 0, 1, 6, 7 and 15.
    let serves: [&[u64]; 3] = [
        &[0, 1, 2, 3, 4, 5, 6, 7],
        &[4, 5, 6, 7, 8, 9, 10, 11],
        &[0, 1, 6, 7, 15],
    ];
    for seed in SEEDS {
        let mut air = Air::new(seed);
        for (n, slots) in serves.iter().enumerate() {
            let mut config = config(n as u8 + 1);
            config.slots = slots.iter().map(|s| 1 << s).sum();
            air.join(config, 80 * n as i64 - 80);
        }
        air.run_for(4 * SECOND);
        let from = air.log.len();
        // Every 37 ms, so at every point of the cycle: to one of the others, and to all.
        for n in 0..300u64 {
            let by = (n % 3) as usize;
            let to = (by + 1 + (n / 3 % 2) as usize) % 3;
            let to = if n % 10 == 9 {
                EVERYONE
            } else {
                address(to as u8 + 1)
            };
            air.send(by, &packet(by as u8 + 1, to, &n.to_be_bytes()))
                .unwrap();
            air.run_for(37_000);
        }
        air.run_for(2 * SECOND);

        let (mut data, mut schedule) = (0, None);
        for sent in &air.log[from..] {
            if let (Some(tu), 2) = (announced(&sent.frame), sent.by) {
                schedule = Some((sent.at, tu));
            }
            let (Some((at, tu)), true) = (schedule, is_data(&sent.frame)) else {
                continue;
            };
            data += 1;
            let slot = (tu + (sent.at - at) / TU) / 64 % 16;
            let to = usize::from(sent.frame[9]).wrapping_sub(1);
            for end in [sent.by, to] {
                // To everyone: only 6 and 7 are everyone's.
                let ok = serves
                    .get(end)
                    .map_or([6, 7].contains(&slot), |s| s.contains(&slot));
                assert!(ok, "seed {seed}: slot {slot}, {} to {to}", sent.by);
            }
        }
        assert!(data >= 299, "{data}");
        // No frame was lost: each packet arrived, once.
        let count: usize = (0..3).map(|n| received(&air, n).len()).sum();
        assert_eq!(count, 270 + 2 * 30, "seed {seed}");
    }
}

#[test]
fn nodes_with_no_slot_in_common_exchange_nothing() {
    let mut air = Air::new(1);
    for (n, slots) in [(1, 0x00ff), (2, 0xff00)] {
        let mut config = config(n);
        config.slots = slots;
        air.join(config, 0);
    }
    air.run_for(2 * SECOND);
    assert_eq!(air.masters(), [mac(2); 2]);
    air.send(0, &packet(1, address(2), b"lost")).unwrap();
    air.send(0, &packet(1, EVERYONE, b"lost")).unwrap();
    air.run_for(5 * SECOND);
    assert!(!air.log.iter().any(|s| is_data(&s.frame)));
}

#[test]
fn many_packets_all_arrive_in_order_and_none_leaves_its_slot() {
    for aggregate in [false, true] {
        let mut air = Air::new(3);
        // A radio keeps its frames in order.
        air.delay = 0;
        // One slot in two, so each has edges.
        for n in 1..=2 {
            let mut config = config(n);
            config.slots = 0x5555;
            config.aggregate = aggregate;
            air.join(config, 0);
        }
        air.run_for(2 * SECOND);
        let mut next = 0u32;
        while next < 1000 {
            let mut data = next.to_be_bytes().to_vec();
            data.resize(1400, 0);
            match air.send(0, &packet(1, address(2), &data)) {
                Ok(()) => next += 1,
                Err(SendError::Full) => air.run_for(20_000),
                Err(e) => panic!("{e}"),
            }
        }
        air.run_for(3 * SECOND);
        let got: Vec<u32> = received(&air, 1)
            .iter()
            .map(|p| u32::from_be_bytes(p[40..44].try_into().unwrap()))
            .collect();
        assert!(got.iter().copied().eq(0..1000), "{} packets", got.len());
        let aggregates = air.log.iter().filter(|s| s.frame[0] == 0x88).count();
        assert_eq!(aggregates > 300, aggregate, "{aggregates}");
        // Behind the packets in the radio's queue, beacons still tell the right time.
        let worst = furthest(&air, 1, 2 * SECOND);
        assert!(worst <= 3, "{worst} TU");
        let mut schedule = (0, 0);
        for sent in &air.log {
            if let (Some(tu), 1) = (announced(&sent.frame), sent.by) {
                schedule = (sent.at, tu);
            } else if is_data(&sent.frame) {
                for at in [sent.at, sent.until] {
                    let tu = schedule.1 + (at - schedule.0) / TU;
                    assert_eq!(tu / 64 % 2, 0, "{} TU", tu % 128);
                }
            }
        }
    }
}

#[test]
fn a_silent_peer_is_dropped() {
    let mut air = three(4);
    air.run_for(3 * SECOND);
    air.stations[0].on = false;
    let left_at = air.now;
    air.run_for(4 * SECOND);
    assert_eq!(air.stations[1].link.peers(), [mac(1), mac(3)]);
    air.run_for(3 * SECOND);
    for n in [1, 2] {
        let left = Event::PeerLeft(mac(1));
        let mut events = air.stations[n].events.iter();
        let (at, _) = events.find(|(_, e)| *e == left).unwrap();
        let silent = at - left_at;
        assert!((4 * SECOND..6 * SECOND).contains(&silent), "{silent}");
        assert!(!air.stations[n].link.peers().contains(&mac(1)));
        let sent = air.send(n, &packet(n as u8 + 1, address(1), b"?"));
        assert_eq!(sent, Err(SendError::NoPeer));
    }
    assert_eq!(air.masters(), [mac(3); 2]);
}

#[test]
fn a_late_node_with_a_better_metric_takes_over() {
    for seed in SEEDS {
        let mut air = three(seed);
        air.run_for(3 * SECOND);
        let mut late = config(0x10);
        late.metric = 525;
        air.join(late, -150);
        air.run_for(3 * SECOND);
        assert_eq!(air.masters(), [mac(0x10); 4], "seed {seed}");
        let from = air.now;
        air.run_for(20 * SECOND);
        let worst = furthest(&air, 3, from);
        assert!(worst <= 3, "seed {seed}: {worst} TU");
    }
}

#[test]
fn when_the_master_vanishes_the_others_elect_another() {
    for seed in SEEDS {
        let mut air = Air::new(seed);
        air.loss = 10;
        for n in 1..=5 {
            air.join(config(n), 50 * i64::from(n) - 150);
        }
        air.run_for(4 * SECOND);
        assert_eq!(air.masters(), [mac(5); 5], "seed {seed}");
        air.stations[4].on = false;
        // 5 s of silence, and the time for the memory of it to die out among the others.
        air.run_for(9 * SECOND);
        assert_eq!(air.masters(), [mac(4); 4], "seed {seed}");
        let from = air.now;
        air.run_for(20 * SECOND);
        let worst = furthest(&air, 3, from);
        assert!(worst <= 3, "seed {seed}: {worst} TU");
    }
}

#[test]
fn a_node_that_cannot_hear_the_master_follows_it_through_another() {
    for seed in SEEDS {
        let mut air = three(seed);
        air.apart.push((0, 2));
        air.run_for(10 * SECOND);
        assert_eq!(air.masters(), [mac(3); 3], "seed {seed}");
        let from = air.now;
        air.run_for(30 * SECOND);
        let worst = furthest(&air, 2, from);
        assert!(worst <= 3, "seed {seed}: {worst} TU");
    }
}

#[test]
fn packets_still_pass_when_most_frames_are_lost_or_late() {
    let mut air = three(5);
    air.loss = 60;
    air.delay = 4000;
    air.run_for(5 * SECOND);
    for n in 0..200u8 {
        air.send(0, &packet(1, address(2), &[n])).unwrap();
        air.run_for(50_000);
    }
    assert_eq!(air.masters(), [mac(3); 3]);
    // The air loses 60 of 100, and AWDL itself sends nothing twice.
    let got = received(&air, 1).len();
    assert!((50..110).contains(&got), "{got}");
}

/// A master beacon of station 0x66, changed from one a real node sent.
fn lie(model: &[u8], metric: u32, windows: u16) -> Vec<u8> {
    let mut frame = model.to_vec();
    let real: [u8; 6] = model[10..16].try_into().unwrap();
    for at in 0..frame.len() - 6 {
        if frame[at..at + 6] == real {
            frame[at + 5] = 0x66;
        }
    }
    frame[43 + 29..43 + 31].copy_from_slice(&windows.to_le_bytes());
    // The type 24 field comes after those of 4, 5 and 18.
    let election = 40 + 76 + 24 + 44 + 3;
    assert_eq!(frame[election - 3], 24);
    for at in [12, 20, 24] {
        frame[election + at..election + at + 4].copy_from_slice(&metric.to_le_bytes());
    }
    frame
}

/// As the protocol has it, whoever claims the best metric is the master, and nothing proves the
/// claim: a liar moves everyone's slots as it likes. That stops traffic while it lasts, and no
/// longer.
#[test]
fn a_node_that_lies_is_followed_until_it_leaves() {
    let mut air = three(6);
    air.run_for(3 * SECOND);
    let model = air.log.iter().rev().find(|s| s.by == 2 && s.frame[30] == 3);
    let model = model.unwrap().frame.clone();
    for n in 0..100u16 {
        air.inject(&lie(&model, u32::MAX, n.wrapping_mul(7919)));
        air.run_for(50_000);
    }
    assert_eq!(air.masters(), [mac(0x66); 3]);
    air.run_for(9 * SECOND);
    assert_eq!(air.masters(), [mac(3); 3]);
    let from = air.now;
    air.run_for(10 * SECOND);
    assert!(furthest(&air, 2, from) <= 3);
    air.send(0, &packet(1, address(2), b"after")).unwrap();
    air.loss = 0;
    air.run_for(2 * SECOND);
    assert_eq!(received(&air, 1).len(), 1);
}

#[test]
fn a_crowd_of_made_up_nodes_does_not_push_a_real_one_out() {
    let mut air = three(7);
    air.run_for(3 * SECOND);
    let model = air.log.iter().rev().find(|s| s.by == 0 && s.frame[30] == 3);
    let model = lie(&model.unwrap().frame.clone(), 1, 0);
    for n in 0..2000u32 {
        let mut frame = model.clone();
        // Its own address, wherever it is said.
        for at in 10..frame.len() - 6 {
            if frame[at..at + 6] == model[10..16] {
                frame[at + 2..at + 6].copy_from_slice(&(n | 1 << 24).to_le_bytes());
            }
        }
        air.inject(&frame);
        air.run_for(5000);
    }
    for (n, others) in [(0, [2, 3]), (1, [1, 3]), (2, [1, 2])] {
        let peers = air.stations[n].link.peers();
        assert!(peers.len() <= 32, "{}", peers.len());
        assert!(others.iter().all(|&o| peers.contains(&mac(o))));
    }
    assert_eq!(air.masters(), [mac(3); 3]);
}

#[test]
fn a_seed_gives_the_same_run_again() {
    let run = |seed| {
        let mut air = three(seed);
        air.run_for(5 * SECOND);
        let frames = air.log.into_iter().map(|s| (s.at, s.by, s.frame));
        frames.collect::<Vec<_>>()
    };
    assert_eq!(run(8), run(8));
    assert_ne!(run(8), run(9));
}
