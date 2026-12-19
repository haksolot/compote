---
id: TASK-2d6ba16b9f06
type: task
slug: usb-usbmuxd-loses-the-iphone-after-an-ipheth-bul
title: "USB: usbmuxd loses the iPhone after an ipheth bulk stall"
created: 2026-12-19T12:13:20Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DoctorCommand.swift
  - docs/troubleshooting.md
blocked_by: []
done_criteria: |
  The cause of the iPhone dropping out of usbmuxd while still plugged in (kernel 'ipheth ... ipheth_rcvbulk_callback: urb status: -32', then usbmuxd 'Attempted to connect to nonexistent device' until the cable is replugged) is identified from a reproduction on the user's machine and iPhone, with each hypothesis below confirmed or ruled out by an experiment recorded in the task log; compote then either avoids the drop or detects it and says how to recover (compote doctor and the compote-device error naming the stall), that behaviour is covered by a test, and docs/troubleshooting.md states the confirmed cause and fix.
criteria_by: creator
method: diagnose
schema: 4
version: 1
---

Observed on 2026-12-19 (Linux omarchy, usbmuxd 1.1.1, libusb 1.0.30, iPhone 00008130-0010393A366A001C on iOS 27.3):
- 13:04:18 the iPhone re-enumerates during an app install; ipheth (iPhone USB Ethernet / NCM) attaches.
- 13:04:48 kernel: ipheth 1-3:4.2: ipheth_rcvbulk_callback: urb status: -32 (EPIPE, endpoint stall).
- 13:05 to 13:10 usbmuxd: "Attempted to connect to nonexistent device 1" every 30 s; Wi-Fi still works.
- 13:10:58 the user replugs; 13:11:25 it comes back. The user had not unplugged it before.
TASK-79e2 documented the same symptom ('RX transfer stalled') with replug or systemctl restart usbmuxd as the workaround, without a cause.

Hypotheses to confirm or rule out, in this order:
1. ipheth and usbmuxd share the device: a stall on ipheth's bulk endpoint takes the whole link down. Test: blacklist or unbind ipheth (the user doesn't need USB tethering), then repeat the load that triggered it.
2. USB autosuspend (/sys/module/usbcore/parameters/autosuspend = 2 s) suspends the link during a lull. Test: power/control = on for the iPhone's device, repeat.
3. Load: an install, the display stream and several clients hitting usbmuxd at once. Test: reproduce with each alone and together.
4. The iPhone switching USB configuration (re-enumeration during install or when an app closes) leaves usbmuxd with a stale device. Test: correlate re-enumerations in the kernel log with drops.

Device task: only one agent at a time uses the iPhone. Don't change system configuration permanently (blacklists, udev rules) without the user's approval; temporary unbind or sysfs writes for an experiment are fine if undone and logged.
