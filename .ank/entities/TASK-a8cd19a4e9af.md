---
id: TASK-a8cd19a4e9af
type: task
slug: compote-setup-installs-every-prerequisite-on-lin
title: compote setup installs every prerequisite on Linux, Windows and macOS
created: 2026-12-20T18:26:20Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/compote/**
  - scripts/**
  - docs/**
  - README.md
blocked_by: [TASK-9fc553cb3783]
done_criteria: |
  On a fresh Linux, Windows and macOS machine, compote setup checks every prerequisite and installs, after one confirmation, each one it can (Swift toolchain, Windows build tools, Apple's device service or usbmuxd, Anisette assets, Developer Mode check), and for each one it cannot (Xcode.xip, Apple ID) prints the exact link and the next command; compote doctor reports the same list with one fix line each; docs/installation.md gives a one-page path per OS; verified on a Windows machine from nothing to compote dev running an app, with each step recorded in the task log.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 1
---

Asked by the user on 2026-12-20 while setting compote up natively on Windows: compote exists to make building, signing and installing iOS apps simple, so getting its prerequisites must be simple too, on every OS.

Prerequisites found by hand on Windows 11 (2026-12-20):
- Apple Devices (Microsoft Store, winget id 9NP83LWLPZ9K -s msstore): provides usbmuxd on 127.0.0.1:27015 (AppleMobileDeviceProcess, not a Windows service). The iPhone must then trust the PC (pair record), else lockdown answers "missing PairRecordData". A first Store install through winget failed with 0x80073CF8 (cancelled) while a reboot was pending; the second, from the Store UI, worked without a reboot.
- Swift.Toolchain 6.4.4 (winget): ships ld64.lld.exe, needed to link Mach-O.
- Microsoft.VisualStudio.2022.BuildTools with VC.Tools.x86.x64 and the Windows 11 SDK: SwiftPM links Package.swift for the host. About 9 GB.
- Windows Developer Mode: symlinks in the extracted SDK.
- Xcode.xip (2 GB for 27.3): needs an Apple ID in a browser; cannot be automated.
- Anisette assets: fetched by compote itself (TASK-8de3).
- Disk: plan for 20 GB free.
