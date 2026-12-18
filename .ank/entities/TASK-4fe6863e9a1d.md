---
id: TASK-4fe6863e9a1d
type: task
slug: wi-fi-feasibility-launch-an-app-over-tcp-with-th
title: "Wi-Fi feasibility: launch an app over TCP with the cable unplugged"
created: 2026-12-18T20:45:16Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  With the USB cable unplugged, compote-device connected to the iPhone by IP address over TCP (pairing record previously read from usbmuxd) launches an installed app through the CoreDevice tunnel, and the task log records the exact commands run, the iOS version and the result; if it can't work, the log records why and what would be needed instead.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/12e98655aa96@0739681
    tree: scope/b08180b210d5
    criteria: 1cbaf6f6da5f
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 3
---

Experiment before building the Wi-Fi feature (see ADR compote-device and ADR targets).

Steps to try:
1. Over USB, enable network connections on the device: lockdown domain
   com.apple.mobile.wireless_lockdown, key EnableWifiConnections = true.
2. Save the pairing record from usbmuxd (UsbmuxdConnection::get_pair_record).
3. Unplug. Connect with idevice's TcpProvider (device IP, port 62078, pairing file).
4. Open CoreDeviceProxy over that lockdown connection, RSD handshake, app service launch.

Find the device IP from the router or the iPhone's Wi-Fi settings for this experiment;
mDNS discovery is a separate task.
