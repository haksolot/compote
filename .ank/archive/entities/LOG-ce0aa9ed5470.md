---
id: LOG-ce0aa9ed5470
type: log
title: "Implemented in compote-device/src/capture (mod: loop, limits, private file; pcapng: format;"
created: 2026-12-22T12:47:44Z
author: worker-1c62-network
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-1c62798f3322
seq: 2
schema: 4
version: 1
---

 network: pcapd) and compote/src/device/capture.rs. capture bluetooth (TASK-969b) is another Source, another CaptureCommand variant, and OutputArgs as is. One local run on Windows: cargo test -p compote -p compote-device passed (172 + 154 + 2), 5 ignored. Not checked: no Wireshark or tshark here, no iPhone, no Linux or macOS build. To look at on the iPhone: over Wi-Fi each captured packet may make more traffic, itself captured, unless pcapd leaves its own out; try it with --duration only.
