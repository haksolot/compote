---
id: LOG-ef8c76f10c01
type: log
title: "Implemented: capture/bluetooth.rs (Source), Watched and refused() shared in capture/mod.rs, compote"
created: 2026-12-22T14:39:21Z
author: worker-969b-bluetooth
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-969b7b12f369
seq: 2
schema: 4
version: 1
---

 capture bluetooth, docs. On Windows: cargo test -p compote -p compote-device passed (177 + 176 + 2, 6 ignored; 2 runs, the second on the committed code); tshark 5.0.1 read 5 made-up packets (command, 2 events, ACL both ways) with the right directions and nothing malformed (1 run; COMPOTE_TSHARK=<path> cargo test -p compote-device --lib -- --ignored tshark). Not checked: an iPhone, Linux and macOS.
