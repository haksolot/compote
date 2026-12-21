---
id: TASK-5dc4d62bd069
type: task
slug: compote-dev-watch-on-device-in-rust-rebuild-rein
title: "compote dev --watch on device in Rust: rebuild, reinstall and relaunch on save"
created: 2026-12-21T18:56:23Z
author: seanl@sean-laptop
status: done
scope:
  - rust/**
  - docs/**
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  Rust compote dev --watch, targeting a real device over USB or Wi-Fi, rebuilds, reinstalls and relaunches the app each time a source file of the project is saved, keeping the console attached between cycles and coalescing saves made during a build; a failed build prints the error and waits for the next save; works on Linux, Windows and macOS (file watching through a cross-platform crate, built in CI on the three); documented in docs/commands.md; verified on the user's iPhone and recorded in the task log.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/048014ed20a8@9470abe
    tree: scope/8bd7bc4c9df9
    criteria: 6a1cc2a71e6c
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 4
---

Replaces TASK-f422, written for the Swift implementation: ADR-8f00 replaces Swift by Rust, so Sean asked on 2026-12-21 for the same feature in Rust. Builds on TASK-9fbc (device code as a library, Rust launch --console and logs) and the Rust compote dev.
