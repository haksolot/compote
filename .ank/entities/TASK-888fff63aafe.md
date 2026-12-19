---
id: TASK-888fff63aafe
type: task
slug: xctest-feasibility-run-a-hand-built-test-bundle
title: "XCTest feasibility: run a hand-built test bundle on the iPhone"
created: 2026-12-19T10:56:08Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  An XCTest bundle with one passing and one failing test, compiled on Linux (as in the watchOS compile experiment) inside a runner app, signed and installed, is run on the iPhone on iOS 27.3 through idevice's dvt xctest; the task log records the commands, how the runner app and the .xctest are laid out and signed, the per-test results as reported by testmanagerd, and the result, or why it can't work.
criteria_by: creator
schema: 4
version: 1
---
