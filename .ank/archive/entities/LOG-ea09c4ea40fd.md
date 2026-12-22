---
id: LOG-ea09c4ea40fd
type: log
title: "2026-12-22, Windows 11, iPhone iOS 27.3: LOG-1151's conclusion was wrong, compote can reach usbmux"
created: 2026-12-22T10:19:31Z
author: seanl@sean-laptop
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-26e364663a42
seq: 2
schema: 4
version: 1
---

 on Windows without Apple Devices running, as a normal user, given Apple's driver package appleusb.inf (552.0.0.0, WHQL-signed, a package separate from the app) is installed. Recipe: (1) create and hold the named event Global\com.apple.MobileDeviceProcess.QueryMuxReady (manual reset, signalled): AppleLowerFilter polls it and re-enumerates the iPhone from configuration 1 (PTP only) to 3 (PTP + usbmux ff/fe/02) in about 1 s, and back to 1 when the event is closed. (2) Do not use WinUSB: CreateFile on {664be590-54bd-4964-8a8c-6cd1314f6dc2} always gives error 50 (120 variants tried); open the device interface {f0b32be3-6678-4879-9230-e43845d805ee} (reference ...#MUX1) that AppleUsbFilter registers, read/write, overlapped. (3) DeviceIoControl: 0x220004 device descriptor; read pipe n = 0x220022 + 4n, data in the output buffer; write pipe n = 0x220041 + 4n, data in the INPUT buffer (put in the output buffer it sends an empty packet); pipe 1 is OUT, 2 is IN; codes read in AppleUsbFilter.dll's dispatch. (4) usbmux v2: version packet, setup packet (07), then TCP whose data packets carry ACK alone (PSH+ACK is refused with a reset and a reason text). Measured with a Python probe and AppleMobileDeviceProcess stopped: lockdownd (62078) answered QueryType, 2 runs of 2. Not verified: pairing, TLS, install or DDI over this path; a PC where Apple Devices was never installed (does Windows Update bring appleusb.inf alone, or must compote setup fetch it from Apple?); running beside Apple Devices (the interface is held then, so use Apple's usbmuxd when it answers); Linux.
