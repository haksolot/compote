---
id: TASK-2cfa787defb3
type: task
slug: watchos-feasibility-install-a-hand-signed-watch
title: "watchOS feasibility: install a hand-signed watch app through the iPhone"
created: 2026-12-19T10:26:28Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: [TASK-df5a83becdbd, TASK-f93e6a24e168]
done_criteria: |
  An iOS app embedding the watch app from the compile experiment in Watch/, signed by hand (rcodesign or the Swift compote's signer) with a free-account profile that includes the watch UDID, is installed on the iPhone through compote-device, and the watch app then appears on the paired Apple Watch and launches; the task log records the commands, the profile contents (UDIDs, entitlements), the iOS and watchOS versions, whether Watch app's automatic install was needed, and the result, or why it can't work and what would be needed instead.
criteria_by: creator
proof:
  - type: commit
    ref: 34a8f53b065c64683707e176f2be5cb34794043e
    criteria: 5cf6007e8735
    via: submitted
schema: 4
version: 4
---

Second experiment of ADR-bcee: proves the install path before the build and signing work. Also try a WKWatchOnly app in a stub container.
