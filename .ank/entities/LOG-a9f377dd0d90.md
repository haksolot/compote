---
id: LOG-a9f377dd0d90
type: log
title: "Prototype in 623f6fa, not run on an iPhone. Seen on Windows: compote dev build gives the unsigned"
created: 2026-12-22T12:38:01Z
author: worker-240b-companion
scope:
  - rust/crates/**
  - docs/**
about: TASK-240b5c7411a4
seq: 2
schema: 4
version: 1
---

 app, 550 KB in debug, in 356 s the first time (SDK modules), under 1 s after; --env background builds it with UIBackgroundModes audio. Computer side against a fake app over an in-memory stream: 16 new tests pass; whole compote and compote-device suites pass (165 + 141 + 2), clippy says nothing about the new code.
