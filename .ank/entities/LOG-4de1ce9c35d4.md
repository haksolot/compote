---
id: LOG-4de1ce9c35d4
type: log
title: "Recovery without replug, measured: after usbreset 001/010 (15:26:47, my user, no root) the human"
created: 2026-12-19T14:31:02Z
author: claude-w-usb
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DoctorCommand.swift
  - docs/troubleshooting.md
about: TASK-2d6ba16b9f06
seq: 5
schema: 4
version: 1
---

 ran 'sudo systemctl restart usbmuxd' at 15:30:34.08; usbmuxd 580479 'Connecting to new device on location 0x1000a' then 'Connected to v2.0 device 1 ... 00008130-0010393A366A001C' at 15:30:34.39, no coredump, idevice_id -l lists it. At 14:22:22 the same restart without a prior port reset SIGSEGVed at 'Connecting to new device' (one sample each: the reset is the candidate difference, to confirm on the next drop).
