---
id: TASK-f0cf9c68e956
type: task
slug: the-developer-disk-image-comes-from-a-compote-re
title: The developer disk image comes from a compote release, not a third-party repository
created: 2026-12-21T10:23:59Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/compote-device/**
  - .github/workflows/**
  - docs/**
blocked_by: []
done_criteria: |
  compote-device downloads the pinned developer disk image from a compote GitHub release instead of doronz88/DeveloperDiskImage, with the same SHA-256 pins; the release is created by a workflow from the pinned upstream commit, after checking that redistribution is acceptable (logged); docs/how-it-works.md lists the new source.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 1
---

Follows ADR-4d50 (proposed 2026-12-21): compote needs nothing installed beside it.
