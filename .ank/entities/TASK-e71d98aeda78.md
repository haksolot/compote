---
id: TASK-e71d98aeda78
type: task
slug: port-local-anisette-to-rust
title: Port local Anisette to Rust
created: 2026-12-18T20:46:18Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-anisette/**
  - rust/Cargo.lock
blocked_by: [TASK-d960024fae94]
done_criteria: |
  A Rust crate generates Anisette headers locally by emulating Apple's ADI code with the unicorn-engine crate, from the same Apple assets as swift-anisette (pinned and SHA-256 checked, reusing ~/.cache/compote/anisette), and a login to Apple with these headers succeeds; unit tests cover asset verification; works on Linux and Windows.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/6dbb97f24057@1e6cedb
    tree: scope/0ec01df3ca2c
    criteria: c45c06f2d970
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 4
---
