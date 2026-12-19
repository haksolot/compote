---
id: TASK-e71d98aeda78
type: task
slug: port-local-anisette-to-rust
title: Port local Anisette to Rust
created: 2026-12-18T20:46:18Z
author: haksolot@omarchy
status: in_progress
scope:
  - rust/crates/compote-anisette/**
  - rust/Cargo.lock
blocked_by: [TASK-d960024fae94]
done_criteria: |
  A Rust crate generates Anisette headers locally by emulating Apple's ADI code with the unicorn-engine crate, from the same Apple assets as swift-anisette (pinned and SHA-256 checked, reusing ~/.cache/compote/anisette), and a login to Apple with these headers succeeds; unit tests cover asset verification; works on Linux and Windows.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 3
---
