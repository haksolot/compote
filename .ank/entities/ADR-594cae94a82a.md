---
id: ADR-594cae94a82a
type: adr
slug: compote-targets-linux-windows-and-macos
title: compote targets Linux, Windows and macOS
created: 2026-12-18T20:44:59Z
author: haksolot@omarchy
status: accepted
scope:
  - rust/**
  - .github/workflows/**
  - scripts/**
constraint: |
  Code under rust/ builds and runs on Linux, Windows and macOS: anything platform-specific has a cfg-gated alternative or a clear error, and the CI builds and tests it on all three.
ratified: b4fd8804f8f0
anchor: 36a9be19369e462f7e8805a6067b889ac3f133a0
verified:
  - by: haksolot@omarchy
    at: 2026-12-18T20:49:11Z
schema: 4
version: 2
---

## Context

The user wants compote usable on Windows, not only Linux. The Swift POC is Linux-centric
(xip extraction, prebuilt Linux tools, usbmuxd socket paths) and is temporary.
idevice supports Windows (Apple's usbmuxd on TCP 27015, or plain TCP for Wi-Fi).

## Decision

- Windows short term: compote in WSL2, talking to the iPhone over Wi-Fi (no USB
  passthrough needed). Verified by an experiment task before it is documented.
- Windows native: the Rust implementation. Compiling the iOS app natively on Windows
  (Swift for Windows + Darwin SDK) is an open question answered by a research task;
  if it fails, the build step stays in WSL2.
- The Swift POC is not ported to Windows.

## Consequences

- No Linux-only API in rust/ without a cfg alternative (paths, sockets, signals,
  file permissions).
- The CI runs the Rust job on ubuntu, windows and macos runners.
