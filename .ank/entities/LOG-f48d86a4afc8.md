---
id: LOG-f48d86a4afc8
type: log
title: "Fixed: both cancelling tests now wait for the helper's first output (syslog line, launched event)"
created: 2026-12-22T11:43:05Z
author: worker-3dc9-flaky
scope:
  - swift/Tests/XToolTests/**
  - swift/Sources/XToolSupport/**
about: TASK-3dc92e2cfa24
seq: 2
schema: 4
version: 1
---

 instead of a fixed sleep. Measured on WSL Debian with a reduced build (swift-frontend + clang: DeviceHelper.swift, the two tests, no swift test). Before, no injected delay, 200 runs 40 at a time: 39 fail, all in cancellingTheReaderStopsTheHelper; after: 200 of 200 pass. After, one at a time: 50 of 50, and 50 of 50 with the helper delayed 0.5 s. With DeviceHelper.stop made a no-op both tests fail, so they still guard the behaviour. The other sleeps in XToolTests need no change: a late task there does not make the test fail.
