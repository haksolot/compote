---
id: LOG-ba4ec31a8c2f
type: log
title: H3 (load) correlation, measured from claude-1d2a's TASK-f097 session files (scratchpad
created: 2026-12-19T14:30:36Z
author: claude-w-usb
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DoctorCommand.swift
  - docs/troubleshooting.md
about: TASK-2d6ba16b9f06
seq: 4
schema: 4
version: 1
---

 tmp-1d2a/.../live/r.err, mtime 14:37:04.28): a USB compote-mirror session ran 14:31:45 to 14:37:04 with the human dragging (touch move lines every ~16 ms); its last lines 'warning: stopping the stream: device socket io failed' / 'Mirror stopped: the tunnel closed' follow a trace at 14:37:04.247, 12 ms after usbmuxd's 'RX transfer stalled' (14:37:04.235). The previous USB session (usb.err, 14:24:48 to 14:29:17, 4.5 min) ended without a stall (window closed). 13:04 drop: during an app install (task body). So all drops with known activity fall during sustained usbmux traffic (CoreDevice tunnel display stream, install), none on an idle link. Not yet a reproduction: no HID input is allowed here, so load will come from afcclient put/get of a 256 MiB file in a loop (scratchpad load.sh), with ipheth bound, then unbound (H1).
