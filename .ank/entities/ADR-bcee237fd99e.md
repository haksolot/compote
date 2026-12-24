---
id: ADR-bcee237fd99e
type: adr
slug: a-watch-app-ships-inside-an-ios-app-and-reaches
title: A watch app ships inside an iOS app and reaches the watch through the paired iPhone
created: 2026-12-19T10:25:42Z
author: haksolot@omarchy
status: superseded
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
constraint: |
  compote builds a watchOS app as a single-target app embedded in Watch/ of an iOS app (a minimal stub container when watch-only), and installs it only through the paired iPhone; watchOS support is written in Rust, never in the Swift implementation.
ratified: 61b4bc622a76
anchor: a829a190a13e9c18d1af8ff618a7b800f38efba9
verified:
  - by: haksolot@omarchy
    at: 2026-12-19T10:29:30Z
schema: 4
version: 3
---

## Context

The Apple Watch has no USB data connection usable by Linux, and sideloaded watch apps
reach it the way App Store ones do: the iOS app carries the watch app in its Watch/
folder, and the iPhone transfers it to the paired watch. Since Xcode 14 a watch app is a
single target (no WatchKit extension). A watch-only app (WKWatchOnly) still ships inside
an iOS container.

ADR-8f00 forbids large features in the Swift proof of concept, and the build and signing
ports to Rust (TASK-30c9, TASK-14c5) are still open.

## Decision

- Shape: single-target watch app in `<App>.app/Watch/<WatchApp>.app`, built for arm64_32
  and arm64. Watch-only apps get a generated iOS stub container.
- Install: through the iPhone (installation_proxy / companion services) via
  compote-device, per ADR-b2de. No direct watch connection.
- Language: Rust. Feasibility experiments start now; build, SDK and signing land after
  their Rust ports.

## Consequences

- The paired watch's UDID must be read from the iPhone and registered with the Apple
  developer account, so the provisioning profiles cover it.
- Free accounts: the watch app takes an App ID of its own out of the 10 per 7 days.
