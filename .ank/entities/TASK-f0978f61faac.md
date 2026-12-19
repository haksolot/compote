---
id: TASK-f0978f61faac
type: task
slug: compote-mirror-a-window-that-shows-and-drives-th
title: "compote-mirror: a window that shows and drives the device"
created: 2026-12-19T10:56:04Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-mirror/**
  - rust/Cargo.toml
blocked_by: [TASK-d53693646cfa]
done_criteria: |
  The new crate rust/crates/compote-mirror opens a winit window that runs compote-device mirror-stream, decodes the HEVC with FFmpeg and shows it scaled with its aspect ratio kept, follows rotation, turns mouse press, move and release into touch lines, the keyboard into text and key lines, and has shortcuts for home and lock; it builds on Linux with cargo build, its pure parts (geometry, key mapping) have unit tests, and on a real iPhone opening an app, scrolling and typing through the window work, recorded in the task log with the latency observed.
criteria_by: creator
proof:
  - type: commit
    ref: e89a1b4
    criteria: ba5f94f47144
    via: submitted
schema: 4
version: 4
---
