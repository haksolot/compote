---
id: LOG-eca354c18f03
type: log
title: Cause confirmed by measurement (WSL Debian, Swift 6.4.4, DeviceHelper.swift and the two real
created: 2026-12-22T11:40:07Z
author: worker-3dc9-flaky
scope:
  - swift/Tests/XToolTests/**
  - swift/Sources/XToolSupport/**
about: TASK-3dc92e2cfa24
seq: 1
schema: 4
version: 1
---

 cancelling tests compiled directly with swift-frontend). Unchanged test: 3 of 3 runs pass. Same test with 'sleep 0.5' before the fake helper's first command: 3 of 3 fail with NSCocoaErrorDomain 260 on /tmp/helper-<uuid>.pid, the CI error. The test sleeps a fixed 200 ms, then reads a file the script may not have written yet; the product code is not involved.
