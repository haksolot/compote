---
id: LOG-8e7a6b619f7f
type: log
title: "3/3 To close the criterion, with omarchy and the PC side by side, from rust/: build with 'cargo"
created: 2026-12-23T00:24:22Z
author: worker-f0ae
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-f0aec8d9f462
seq: 3
schema: 4
version: 1
---

 build --locked -p compote-airdrop --example ble', then run target/debug/examples/ble (ble.exe on Windows). (a) omarchy 'ble listen 40', and within 5 s the PC 'ble advertise 20': the counts must start, then fall to 0 about 20 s later. (b) the reverse. (c) kill, in each direction: 'ble listen 40' on one, 'ble advertise 60' on the other, killed after about 15 s (Windows: taskkill /F /IM ble.exe; Linux: pkill -KILL -x ble): the counts must fall to 0. listen prints only counts, mean strength in dBm and our bytes. On BlueZ, several advertisements read together count as one, so the count is a minimum.
