---
id: TASK-dfe8d68d4f27
type: task
slug: on-linux-compote-says-so-when-usbmuxd-dropped-a
title: On Linux, compote says so when usbmuxd dropped a plugged iPhone
created: 2026-12-24T15:15:26Z
author: orchestrator
status: open
scope:
  - rust/crates/compote/src/doctor.rs
  - rust/crates/compote/src/device/**
  - docs/troubleshooting.md
blocked_by: []
done_criteria: |
  On Linux, when the system lists an iPhone on USB and usbmuxd does not, compote devices, doctor and the commands that wait for a device say that usbmuxd dropped it and to unplug it for a few seconds and plug it again, instead of saying that none is connected; tested against a made-up USB list and a fake usbmuxd, and seen on a real one.
criteria_by: creator
schema: 4
version: 1
---

Seen on omarchy on 2026-12-24, twice of two: plugging the iPhone starts usbmuxd 1.1.1, which fails to read it (LIBUSB_ERROR_NOT_FOUND, LIBUSB_ERROR_NO_DEVICE) and forgets it. compote devices then prints nothing. Worth a look: whether compote could reach the iPhone itself then, as it does without usbmuxd.
