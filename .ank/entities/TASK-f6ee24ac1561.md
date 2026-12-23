---
id: TASK-f6ee24ac1561
type: task
slug: compote-debug-a-closure-in-a-swift-expression-ki
title: "compote debug: a closure in a Swift expression kills lldb of a toolchain with assertions"
created: 2026-12-23T11:16:30Z
author: orchestrator
status: open
scope:
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  On Windows, in compote debug, 'expression -- pot.fruits.map(\.grams).reduce(0, +)' gives its value or an error, and lldb goes on, with the toolchain compote setup installs; with a +Asserts toolchain on the PATH compote avoids the crash or says which toolchain to use.
criteria_by: creator
schema: 4
version: 1
---

Seen on 2026-12-23, see the log of TASK-178b35acb814: lldb 6.4.4+Asserts aborts in the SIL ownership verifier. Try the toolchain of compote setup first.
