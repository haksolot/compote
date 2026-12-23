---
id: ADR-c1dbd14b696f
type: adr
slug: compote-s-device-protocols-become-its-own-rust-l
title: compote's device protocols become its own Rust library, replacing idevice piece by piece
created: 2026-12-21T23:54:52Z
author: seanl@sean-laptop
status: accepted
scope:
  - rust/crates/compote-device/**
  - rust/Cargo.toml
constraint: |
  Each Apple device protocol compote uses (usbmux, lockdown and pairing, RemoteXPC/RSD, AFC, installation_proxy, the image mounter, debugserver, syslog and crash reports) moves from idevice into compote's own crate, one protocol at a time and only with tests against a fake peer and a check on a real device, until compote depends on no idevice; until then idevice stays pinned, and a fix it lacks is a patch in vendor/ with its upstream issue named.
amends: [ADR-b2dec362e62b]
ratified: 7a4860a835a1
anchor: 86cb729839577341517a30c7d8d8bf981c1bc5cf
verified:
  - by: seanl@sean-laptop
    at: 2026-12-23T02:02:27Z
schema: 4
version: 2
---

Context: Sean asked on 2026-12-22 that compote become its own Rust library in time, after TASK-273d had to vendor and patch idevice 0.1.68 to fix an AFC panic (upstream issue jkcoxson/idevice#155). ADR-4d50 already asks compote to need nothing installed beside it; TASK-26e3 already writes compote's own usbmux. This ADR extends that to every protocol compote-device speaks.

Why piece by piece: idevice works today and covers what compote ships (install, launch, logs, crashes, Wi-Fi). Rewriting it at once would stop the Rust switch (TASK-e8dd). Each protocol moves when compote needs to change it (a bug, a missing feature, usbmux for independence), behind compote-device's own API, so the callers (compote, compote-mirror) do not change.

What it costs: compote owns the maintenance of these protocols across iOS releases, which idevice's maintainers carry today. The library is published as a crate (name to choose) only when its API holds; until then it is a module set inside compote-device.

Amends ADR-b2de: device communication still lives in compote-device, but no longer through idevice in the long run.
