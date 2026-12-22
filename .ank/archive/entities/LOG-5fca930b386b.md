---
id: LOG-5fca930b386b
type: log
title: "Clauses, each a test: 1 frames built and read (golden bytes written by hand from owly's SPEC, and"
created: 2026-12-22T16:37:56Z
author: worker-15f7-awdl
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-15f775be5022
seq: 1
schema: 4
version: 1
---

 frames of a real capture); 2 A-MSDU both ways; 3 only a Radio trait (send, receive) and the caller's clock; 4 three nodes elect one master; 5 followers within 3 TU of it, read from the beacons on the air, not from the code's own state; 6 IPv6 only in slots both ends serve; 7 a silent peer dropped; 8 malformed frames refused, seeded property test; 9 lost frames, delay, drift, late node, vanished master, lying master. Real captures exist: owly's tests/captures (MIT, iOS 26.x, anonymised, commit b611c30).
