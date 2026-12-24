---
id: TASK-ee79c2e2381b
type: task
slug: the-swift-compote-tells-compote-device-which-dev
title: The Swift compote tells compote-device which device the user named, not the one it found
created: 2026-12-22T22:22:41Z
author: worker-c23f
status: closed
scope:
  - swift/Sources/XToolSupport/**
  - swift/Tests/**
blocked_by: []
done_criteria: |
  When the user gave no --udid, the Swift compote's launch and dev run make compote-device ask before it mounts the developer disk image on a device compote has never worked with, and that device is not remembered as named; with --udid nothing is asked; a test covers the arguments passed in both cases.
criteria_by: creator
schema: 4
version: 2
---

Found in TASK-c23fb3543d42. compote-device takes a device given with --udid as named by the user: it doesn't ask, and remembers it. The Swift compote always passes --udid (DeviceHelper.arguments), also for the only device it found by itself, so its launch and dev run mount the image on an unknown iPhone without a word. It also reads the helper's stderr through a pipe (DeviceHelper.run), where compote-device sees no terminal and refuses to ask: the question has to be asked by the Swift side, or by a helper command run on the terminal first, as compote-mirror does with mirror-device. Moot if the Rust compote becomes the default first (TASK-e8dd).
