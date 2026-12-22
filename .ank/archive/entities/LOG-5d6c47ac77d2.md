---
id: LOG-5d6c47ac77d2
type: log
title: "smoltcp 0.14 alone does not survive losses, seen on the simulated air (TCP alone, 10 MB): 2.33 MB/s"
created: 2026-12-22T17:21:40Z
author: worker-6e92-transfer
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-6e92f656e441
seq: 2
schema: 4
version: 1
---

 with none, but at 1 % the connection dies. It resends one hole for each fast retransmit, then waits for its timer; every retransmission also drops the RTT sample, so the timer doubles (1, 2, 4, 8, 16 s seen) and never comes back, until nothing is heard for 20 s. No setting changes that. A real card resends by itself, which the simulation leaves out, but compote does not count on it: net/recovery.rs resends from below TCP what the selective acknowledgements show to be lost. jktcp was not an option (no listen).
