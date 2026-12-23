---
id: LOG-dae8ed87479d
type: log
title: Heard by a second device, 2026-12-23, between this laptop (Windows 11, Intel AX201's Bluetooth) and
created: 2026-12-23T00:33:04Z
author: orchestrator
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-f0aec8d9f462
seq: 5
schema: 4
version: 1
---

 a Linux desktop (BlueZ), examples/ble, the exact bytes compared. Windows sends for 10 s: Linux hears 73 in 10.0 s, about -69 dBm, then 0. Linux sends for 10 s: Windows hears 15 in 9.4 s, about -65 dBm, then 0. One run each. Sender killed: BlueZ has no advertisement left 1 s later and Windows hears none after about 1 s (1 run). Windows goes on: about 11 s after the kill, then silence for the 43 s that followed (1 run; another run still heard it 9 s after, when it ended). It ends by itself and carries nothing about the user. Not seen: the errors for Bluetooth off or absent on a real system; whether an iPhone wakes to either, Windows' interval and connectable flag being its own choice.
