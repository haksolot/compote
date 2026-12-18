---
id: LOG-ef44914dd6bf
type: log
title: "Verified on the iPhone 15 Pro (iOS 27.3) over USB: compote wifi status -> 'not paired for Wi-Fi (on"
created: 2026-12-18T21:32:15Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/**
  - docs/**
about: TASK-e6ba483061f8
seq: 2
schema: 4
version: 1
---

 USB...)'; compote wifi enable twice, both exit 0, same record path ~/.config/compote/devices/<udid>/remote-pairing.plist (0600, folders 0700); second run reuses and re-verifies the saved record; status -> 'paired for Wi-Fi (on USB)'. The stored record opened the Wi-Fi tunnel (rsd-services: 85 services). Removed compote-device's --host/--pairing-file and rp-pair (lockdown over TCP is a dead route per TASK-4fe6). Docs: corrected two inherited claims that install works over Wi-Fi through usbmuxd.
