---
id: LOG-9fe062ce76bb
type: log
title: "First CI run of PR 21 (935297ee): Rust fails on the three systems, each time in the tests. Windows:"
created: 2026-12-24T13:36:43Z
author: orchestrator
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 19
schema: 4
version: 1
---

 the PATH checks of test-get.ps1, run nowhere else, gave a variable twice. macOS: a test killed compote before compote-adi had greeted. Linux: cargo 1.100 no longer puts tests in a folder named deps, so the guard did not see a test and one downloaded Apple's 225 MB of files, with no login; three tests did not find their stand-in program either. The guard now knows a test by the hash that ends its name. Windows, cargo 1.95, 1 run: 925 passed, 13 ignored. cargo 1.95's experimental option for the new layout doesn't build our dependencies on Windows.
