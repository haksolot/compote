---
id: LOG-46b3f3885acc
type: log
title: "Where appleusb.inf comes from, 2026-12-22: C:\\Windows\\INF\\setupapi.dev log shows Windows Update"
created: 2026-12-22T10:24:02Z
author: seanl@sean-laptop
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-26e364663a42
seq: 3
schema: 4
version: 1
---

 itself (wuaucltcore.exe, 'Install Windows Update driver - usb\vid_05ac&pid_12a8') installed AppleUsb.inf 552.0.0.0 on this laptop on 2026-11-24; catalog.update.microsoft.com lists it alone ('Apple, Inc. USBDevice Driver Update (552.0.0.0)', 86 KB). So the driver does not need Apple Devices, and compote setup can fetch that package from Microsoft when Windows has not. Not seen on a PC that never had Apple Devices. Sean decided the same day that compote is its own dependency: its own usbmux is the way in on Windows and Linux.
