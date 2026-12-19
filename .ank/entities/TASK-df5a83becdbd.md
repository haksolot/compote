---
id: TASK-df5a83becdbd
type: task
slug: watchos-feasibility-compile-a-watch-app-on-linux
title: "watchOS feasibility: compile a watch app on Linux for arm64_32 and arm64"
created: 2026-12-19T10:25:58Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote/**
blocked_by: []
done_criteria: |
  A single-target SwiftUI watch app is compiled on Linux with the Swift toolchain against WatchOS.sdk and the watchOS Swift libraries taken from Xcode.xip, producing an executable whose lipo -info lists arm64_32 and arm64; the task log records the exact files extracted from the xip, the commands run, the Swift and SDK versions and the result, or why it can't work and what would be needed instead.
criteria_by: creator
proof:
  - type: commit
    ref: a6e6d8ef639b5a7264b7124afc873bc32d6fea96
    criteria: c91db40f27fb
    via: submitted
schema: 4
version: 4
---

Experiment before the Rust build and SDK work (ADR-bcee). Extract Platforms/WatchOS.platform and the toolchain's usr/lib/swift/watchos by hand next to the existing Darwin SDK; try swift build with --triple arm64_32-apple-watchos and arm64-apple-watchos, then lipo the two. No code has to land: the log is the deliverable.
