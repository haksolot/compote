---
id: TASK-b82bf3beec77
type: task
slug: mount-the-cryptex-developer-disk-image-on-device
title: Mount the Cryptex developer disk image on devices the personalized one doesn't cover
created: 2026-12-18T20:46:45Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/DeveloperDiskImage.swift
  - docs/**
blocked_by: []
done_criteria: |
  When the personalized image's build manifest has no identity for the device (ApChipID/ApBoardID), compote-device installs the Cryptex1 variant through cryptexd instead (files pinned and SHA-256 checked per the downloads ADR); the choice logic is unit-tested with manifests; docs/how-it-works.md updated.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 1
---
