---
id: LOG-66cf8fc9e46e
type: log
title: "2/3 Done: compote_airdrop::ble (Advertiser::start, stopped, drop stops it), src/ble/winrt.rs and"
created: 2026-12-23T00:24:16Z
author: worker-f0ae
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-f0aec8d9f462
seq: 2
schema: 4
version: 1
---

 src/ble/bluez.rs, and the tool examples/ble.rs (advertise, listen). Errors: Off, Absent, Unsupported, Busy, NoService, Stopped; nothing switches Bluetooth on or off. When it is off, the user switches it on in the system's settings; when it is absent, an adapter or its driver is needed. New crates: zbus 6.8 on Linux (pure Rust), windows 0.62.2 on Windows (shares the windows-core already locked). Seen: Windows, as a plain user, reported Started for these bytes in 3 runs out of 3 (8 s, 3 s, and one killed after 3 s, after which a new one started). A listener on the same PC heard 0 during the 8 s run, which proves nothing either way. Linux: tested only against a BlueZ made for the test on a private dbus-daemon, in Debian in WSL, which has no Bluetooth. Not seen: a second device receiving either one, a real BlueZ, that the radio goes quiet after a kill on Windows, and the Off and Absent errors on a real Windows. Known limit: BlueZ says nothing when Bluetooth is switched off during an advertisement.
