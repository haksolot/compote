---
id: LOG-d84e82c85fb7
type: log
title: "Journal (journalctl -o short-precise) for 2026-12-19, four drops, kernel ipheth 'urb status: -32'"
created: 2026-12-19T14:26:38Z
author: claude-w-usb
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DoctorCommand.swift
  - docs/troubleshooting.md
about: TASK-2d6ba16b9f06
seq: 2
schema: 4
version: 1
---

 vs usbmuxd 'RX transfer stalled': 12:09:15.66 ipheth / 12:09:20.62 usbmuxd (+5.0 s); 13:04:46.94 usbmuxd / 13:04:48.85 ipheth (usbmuxd FIRST, -1.9 s); 14:18:03.45 ipheth / 14:18:04.40 usbmuxd (+0.95 s); 14:37:04.24 usbmuxd / 14:37:05.72 ipheth (usbmuxd FIRST, -1.5 s). The order alternates: both IN endpoints (iface 1 mux ff/fe/02 and iface 2 NCM ff/fd/01 of config 4) stall together, so the ipheth stall does not precede the mux stall. No 'USB disconnect' or re-enumeration between connect and stall in 3 of 4 (connected 26 min, 67 min, 13 min before); 13:04 came 28 s after one. usbmuxd logs 'Removed device 1' at the stall and never re-adds (no hotplug event since the device never leaves the bus); a usbmuxd restart in that state (14:22:22) found it ('Connecting to new device on location 0x10009') then SIGSEGV at usbmuxd+0x8b98. Now: power/control=on, runtime_status=active, autosuspend_delay 2000 ms on 1-3 (power/control=on means runtime autosuspend is disabled). Fourth drop at 14:37:04 is live: lsusb shows 001/010, idevice_id -l empty, usbmuxd 'nonexistent device 1' every 30 s.
