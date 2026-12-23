---
id: TASK-34eb4cd66aab
type: task
slug: remove-the-swift-implementation
title: Remove the Swift implementation
created: 2026-12-23T00:23:20Z
author: orchestrator
status: open
scope:
  - swift/**
  - .github/workflows/**
  - scripts/**
  - docs/**
  - README.md
blocked_by: [TASK-e8dd116e653f]
done_criteria: |
  swift/ is gone from the tree, with its CI jobs and release steps; nothing left in the repo builds, tests or names it as current; what the Rust crates took from xtool and swift-anisette keeps its licence and credit; a release made after it installs and runs the full flow new, dev, logs, crashes on Linux and Windows; the open tasks that only concern the Swift implementation are closed with the reason. The git history is left as it is.
criteria_by: creator
schema: 4
version: 1
---

Sean, 2026-12-23: the whole of compote in Rust, xtool's legacy gone. The Swift toolchain stays: the users' apps are written in Swift.
