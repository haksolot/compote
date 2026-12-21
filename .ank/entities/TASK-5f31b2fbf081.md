---
id: TASK-5f31b2fbf081
type: task
slug: compote-setup-installs-a-pinned-swift-toolchain
title: compote setup installs a pinned Swift toolchain itself, with what host builds need
created: 2026-12-21T10:23:59Z
author: seanl@sean-laptop
status: in_progress
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
blocked_by: []
done_criteria: |
  compote setup downloads a pinned Swift toolchain for the host (Linux x86_64/aarch64, Windows x86_64), checks its SHA-256 (ADR-3c99), installs it in compote's directories and compote dev build uses it without PATH or SDKROOT set by the user; on Windows, compiling Package.swift no longer needs Visual Studio Build Tools installed by hand (a pinned linker and Windows SDK pieces fetched by compote, or manifests evaluated without a host link), with the licence of each piece checked and logged; a fresh Windows account builds and runs a SwiftUI app with only compote installed, recorded in the task log.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 2
---

Follows ADR-4d50 (proposed 2026-12-21): compote needs nothing installed beside it.
