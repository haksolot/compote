---
id: TASK-81dbfdebf84a
type: task
slug: compote-setup-says-what-it-will-download-before
title: compote setup says what it will download before it starts
created: 2026-12-24T14:50:41Z
author: orchestrator
status: done
scope:
  - rust/crates/compote/src/setup.rs
  - rust/crates/compote/src/doctor.rs
  - rust/crates/compote/src/toolchain/**
blocked_by: []
done_criteria: |
  Before it installs its own Swift, compote setup says how much it downloads and how much disk it takes, and why it does so when another Swift is there; the parts of one file are not shown as the same download twice; compote doctor tells compote's own Swift from another, and says when setup would still install one. Tests cover the three.
criteria_by: creator
proof:
  - type: commit
    ref: 6119ba14
    criteria: 320ababfe2fc
    via: submitted
schema: 4
version: 3
---

Seen on Windows on 2026-12-24, in the trial of the first archives (TASK-e8dd): doctor said that Swift 6.4.4 was ready, then setup downloaded 1.2 GB and took 3.5 GB of disk without a word before.
