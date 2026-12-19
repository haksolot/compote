---
id: LOG-b0329f2fc81e
type: log
title: "In the live stuck state (since 14:37:04): ./target/debug/compote-device info -> 'error: no device"
created: 2026-12-19T14:28:45Z
author: claude-w-usb
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DoctorCommand.swift
  - docs/troubleshooting.md
about: TASK-2d6ba16b9f06
seq: 3
schema: 4
version: 1
---

 connected' rc=1; devices --transport usb -> []; /sys/bus/usb/devices/1-3 still 05ac:12a8 config 4 with iface 1 (ff/fe/02, usbmux, no kernel driver) and iface 2 (ipheth). My user has rw on /dev/bus/usb/001/010 through a uaccess ACL. usbreset 001/010 at 15:26:47.29 (USBDEVFS_RESET, no root): kernel 'reset high-speed USB device number 10', ipheth disconnected and re-attached (NCM re-enabled), device number unchanged; usbmuxd logged nothing new and idevice_id -l stayed empty: a port reset raises no add event, so usbmuxd (libusb hotplug) does not take the device back. docs/troubleshooting.md and DoctorCommand say 'sudo systemctl restart usbmuxd' brings it back; at 14:22:22 that restart SIGSEGVed instead (unreset device). Next: ask the human for that restart now that the device was reset.
