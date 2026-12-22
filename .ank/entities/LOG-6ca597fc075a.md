---
id: LOG-6ca597fc075a
type: log
title: "Sources, no code copied: owly (MIT, b611c30): docs/SPEC.md 3.5, 4, 5, 6.3, 8, 9, open-questions,"
created: 2026-12-22T17:37:24Z
author: worker-6e92-transfer
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-6e92f656e441
seq: 7
schema: 4
version: 1
---

 implementation (flags), captures' README and packets; the list of names in proto/mdns.rs and driver/mdns.rs and the start of owly-awdl/src/ip.rs were seen. In crates/omdrop-owl (GPL) only file names were listed. smoltcp's code (0BSD) was read. owly's 3 captures: mDNS payloads are blank, and those there are come from the computer, not from the iPhone, so our records are unverified. TCP headers are whole: the iPhone's SYN has MSS 1440, window scale 6, timestamps and SACK permitted; it connects to the port of the SRV record (8771), and listens on 8770; it sent no neighbour solicitation. We answer its SYN in a test.
