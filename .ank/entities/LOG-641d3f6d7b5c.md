---
id: LOG-641d3f6d7b5c
type: log
title: Seen on the kernel's simulated cards (7.3.8), two computers, one with NetworkManager 1.58 and one
created: 2026-12-22T23:56:11Z
author: worker-cd6f
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - rust/Cargo.toml
  - rust/Cargo.lock
  - docs/**
about: TASK-cd6f131aaa48
seq: 5
schema: 4
version: 1
---

 with wpa_supplicant alone: 20 runs of 20 with the final code, up to 8 at once. Each run, on both: a card not listed is refused; IPv6 over AWDL both ways; no interface left and the Wi-Fi connected after a normal end, SIGTERM, kill -9 of the helper, of its caller, of both then a new start, of both then a restore. The channels are read every 10 ms or so: never one for the station while the cell has one, and the cell always on 6. A look, not a proof between two looks. Fixed on the way: b56532f, 65a7c00, 1647e4f, 55f65b9.
