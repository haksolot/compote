---
id: LOG-75fae5e6b2b6
type: log
title: For the callers (6e92, cd6f). awdl::Link::new(radio, Config, now); poll(now) gives events;
created: 2026-12-22T16:50:31Z
author: worker-15f7-awdl
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-15f775be5022
seq: 5
schema: 4
version: 1
---

 wake_at(now); send(now, ipv6 packet). Times in us of one clock; Radio::receive gives the time heard, which matters to 1 TU. One channel, never hopped. Radio must keep order and send soon: the link gives it at most ~4 ms in advance, reckoned at 24 Mb/s; a slower rate runs over the slot's end and makes beacons late. Packets from a node are dropped until it is a peer (master beacon and version), so an early TCP SYN is lost and must be sent again. A group packet goes in the slots most peers share, once: mDNS must repeat. Nothing is sent twice.
