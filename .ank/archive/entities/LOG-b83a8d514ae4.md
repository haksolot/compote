---
id: LOG-b83a8d514ae4
type: log
title: "Verified on iPhone 15 Pro iOS 27.3, cable unplugged, no flag: compote devices lists 'iPhone de Sean"
created: 2026-12-18T23:59:25Z
author: claude-compote
scope:
  - swift/Sources/XToolSupport/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-578b955f6642
seq: 2
schema: 4
version: 1
---

 [Wi-Fi 192.168.1.18:49152]'; compote dev --env dev built, installed over Wi-Fi, launched, showed print(), Logger lines, then the crash ('Fatal error: Index out of range') and the crash summary with the app frame marked, report Hello-2026-12-19-005655.ips pulled over Wi-Fi (crashreportmover shim flush works); compote logs --all-processes 3036 lines in 6 s; compote crashes --env dev lists the new report. Cable plugged in: compote devices shows USB; --network forces Wi-Fi for logs (9183 lines/8 s), crashes, launch; --usb --host is refused. --host 192.168.1.18 (port defaults to 49152) reaches the device and saves last-address (0600); later commands use it without mDNS. compote uninstall stays USB-only (libimobiledevice) and now only accepts --udid. No compote-device left after any run.
