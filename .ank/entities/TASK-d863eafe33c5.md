---
id: TASK-d863eafe33c5
type: task
slug: compote-install-keeps-the-bundle-id-of-an-alread
title: compote install keeps the bundle ID of an already-signed app
created: 2026-12-18T21:47:42Z
author: claude-compote
status: done
scope:
  - swift/Sources/XKit/**
  - swift/Sources/XToolSupport/**
blocked_by: []
done_criteria: |
  Installing an .ipa produced by compote dev build --sign does not add a second XTL-<team>. prefix to its bundle ID (it registers no new App ID), covered by a unit test of the bundle ID rewrite and verified on a device.
criteria_by: creator
proof:
  - type: commit
    ref: 463dd96
    criteria: 2cc6553e6685
    via: submitted
schema: 4
version: 3
---
