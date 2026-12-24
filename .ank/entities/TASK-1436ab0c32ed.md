---
id: TASK-1436ab0c32ed
type: task
slug: unicorn-runs-in-a-program-of-its-own-so-that-com
title: Unicorn runs in a program of its own, so that compote stays under the MIT licence
created: 2026-12-24T10:31:51Z
author: orchestrator
status: done
scope:
  - rust/crates/compote-anisette/**
  - rust/crates/compote/**
  - rust/Cargo.toml
  - scripts/**
blocked_by: []
done_criteria: |
  compote and compote-device link no GPL library: a check in CI fails if one comes back in their dependencies. The part that runs Apple's code in Unicorn is a separate program under GPL-2.0, with only dependencies compatible with it, that compote starts when it needs login headers and talks to through a documented protocol; compote finds it beside itself, says in one message what to do when it is missing or fails, and leaves none running. The archives carry it with its licence and the way to its complete source, Unicorn's included. Saved logins go on without a new code, and a real login succeeds, recorded in the log.
criteria_by: creator
method: tdd
proof:
  - type: commit
    ref: 86adbe52
    criteria: aa5b0e27f0b5
    via: submitted
schema: 4
version: 9
---
