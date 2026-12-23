---
id: TASK-e2e1a91c85c8
type: task
slug: clippy-d-warnings-fails-on-compote-photos-rs-man
title: "clippy -D warnings fails on compote: photos.rs, manual_is_multiple_of"
created: 2026-12-23T01:12:31Z
author: worker-b08c
status: open
scope:
  - rust/crates/compote/src/device/photos.rs
blocked_by: []
done_criteria: |
  cargo clippy --locked -p compote --all-targets --no-deps -- -D warnings exits 0 with Rust 1.95.
criteria_by: creator
schema: 4
version: 1
---

Seen once with Rust 1.95 on Windows at src/device/photos.rs:145, while working on TASK-b08c.
