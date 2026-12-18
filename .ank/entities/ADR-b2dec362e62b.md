---
id: ADR-b2dec362e62b
type: adr
slug: device-communication-lives-in-compote-device-rus
title: Device communication lives in compote-device (Rust, idevice)
created: 2026-12-18T20:44:58Z
author: haksolot@omarchy
status: accepted
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/**
  - swift/Sources/XKit/**
constraint: |
  New code that talks to an iOS device is written in rust/crates/compote-device on top of the idevice crate; the Swift implementation only invokes that helper.
ratified: e151e9112468
anchor: cb16b743dac10958102285325a2ef3a8903b78d6
verified:
  - by: haksolot@omarchy
    at: 2026-12-18T20:49:11Z
schema: 4
version: 2
---

## Context

The Swift implementation inherited from xtool talks to devices through libimobiledevice
and usbmuxd. That stack can't launch apps on iOS 17+ (debugserver is gone, CoreDevice
needs an RSD tunnel), can't reach a device over Wi-Fi on Linux (Linux usbmuxd is USB
only), and its DDIMounter calls fatalError on Linux.

The idevice crate (MIT) implements CoreDeviceProxy with a userspace TCP stack (no root),
RSD, the personalized developer disk image, app service launch with a stdio socket,
crash reports, AFC and installation_proxy, over usbmuxd or plain TCP, on Linux,
Windows and macOS.

compote-device was added this way for launch, DDI and crash reports, and verified on an
iPhone 15 Pro on iOS 27.3.

## Decision

Every new device feature (Wi-Fi, install, debug, ...) goes into compote-device. The Swift
code calls it as a subprocess: human messages on stderr, `@compote {json}` events on
stderr, data on stdout.

## Consequences

- The device layer is already in the long-term language: it moves to the Rust compote
  unchanged, as a library.
- Installing compote needs Rust (scripts/install.sh checks it).
- Existing Swift device code (install over usbmuxd, logs over syslog_relay) keeps working
  until it is moved; moving it is tracked as tasks, not done opportunistically.
