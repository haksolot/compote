---
id: LOG-816accab914d
type: log
title: "bc40c7a: compote-device split into lib (compote_device: Link over USB/usbmuxd or the Wi-Fi tunnel,"
created: 2026-12-21T16:05:09Z
author: worker-9fbc
scope:
  - rust/**
about: TASK-9fbc591772ec
seq: 1
schema: 4
version: 1
---

 apps, syslog, crashes, pull, ensure_ddi, launch; events through an OnEvent callback) + thin bin with unchanged commands and @compote lines. Rust compote gains devices/launch(--console)/logs/crashes in process. Compared with Swift sources (DevicesCommand, LaunchCommand, AppRunner, LogsCommand, CrashesCommand, ConnectionOptions, CrashReport) and ported their tests (LogsTests, CrashReportTests, HelperLogsTests parts): options and texts match by reading; --help checked by running. cargo test -p compote -p compote-device: 101 + 90 passed (1 run); clippy clean on both (only the known anisette profile.rs:352 warning). NOT verified on device: on 2026-12-21 17:00 Apple Mobile Device Service answered on 127.0.0.1:27015 but listed no device (compote-device devices -> [], info -> no device connected) and Windows showed no Apple/iPhone PnP device: the iPhone was not plugged in. Still to do: run devices/launch/launch --console/logs/crashes on the iPhone over USB, Wi-Fi if a record exists, then ank done. Differences kept on purpose: launch downloads the DDI only when it must mount it (Swift always fetched it first); doctor still lists devices through the helper. Not checked: Linux, macOS, the Swift binary itself.
