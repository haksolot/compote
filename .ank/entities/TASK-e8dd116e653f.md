---
id: TASK-e8dd116e653f
type: task
slug: switch-the-default-compote-binary-to-rust
title: Switch the default compote binary to Rust
created: 2026-12-18T20:46:22Z
author: haksolot@omarchy
status: done
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
blocked_by: [TASK-9fbc591772ec, TASK-85fc3927b3f8, TASK-14c5ea267528, TASK-9fc553cb3783, TASK-5dc4d62bd069, TASK-b08c7e77fd0f, TASK-3b11a30c5f79, TASK-3c06f9194e57, TASK-3013c9d2f3a5]
done_criteria: |
  Every Swift subcommand has a Rust equivalent verified on a device, except dev build-server (TASK-f2cf), dev run --simulator (TASK-645d, macOS only) and the hidden _emulate, which Sean let follow the switch on 2026-12-23; install.sh, the releases and the docs ship and describe the Rust binary; the full flow new, dev, logs, crashes works on Linux and on Windows; the Swift implementation is marked deprecated in README.
criteria_by: creator
proof:
  - type: commit
    ref: 0ff6ed4c
    criteria: 9a9e56797aaf
    via: submitted
schema: 4
version: 28
---
