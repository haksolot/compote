---
id: TASK-273dd36cf43e
type: task
slug: compote-device-an-afc-upload-that-fails-reports
title: "compote-device: an AFC upload that fails reports its error instead of panicking in idevice's debug_assert"
created: 2026-12-21T23:24:07Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/compote-device/**
  - rust/Cargo.toml
  - rust/Cargo.lock
blocked_by: []
done_criteria: |
  A compote install whose AFC upload fails (seen on 2026-12-21 with the iPhone locked, over Wi-Fi) ends with an error that names the AFC failure, in debug and release builds alike, and never panics in idevice's AFC debug_assert; the cause is found in idevice or in compote-device's use of it, fixed there (upstream patch, pinned fork or a change in compote-device), and a regression test reproduces the failing upload without a device.
criteria_by: creator
method: diagnose
proof:
  - type: test
    ref: "cargo test -p compote-device --lib install:: (49e88d2), red without the close fix"
    criteria: 3a9151b72ad0
    via: submitted
schema: 4
version: 3
---

Found by TASK-e8dd (LOG-19a6): the one `compote install` tried on the iPhone, locked and on Wi-Fi only, panicked in a debug_assert of idevice's AFC client, which hid the upload error behind it. Sean chose on 2026-12-22 to try fixing it ourselves rather than only reporting it upstream.
