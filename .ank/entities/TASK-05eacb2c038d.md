---
id: TASK-05eacb2c038d
type: task
slug: build-openapplemacrosserver-for-windows-and-linu
title: Build OpenAppleMacrosServer for Windows and Linux in CI, reproducibly per release
created: 2026-12-20T20:54:02Z
author: seanl@sean-laptop
status: done
scope:
  - .github/workflows/**
  - scripts/**
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  A CI workflow builds OpenAppleMacrosServer from a pinned OpenAppleMacros tag for windows-x86_64, linux-x86_64 and linux-aarch64 and publishes the binaries with their SHA-256 on a compote release; bumping the tag is a one-line change documented in docs; compote sdk install fetches the binary for its host, checks the pinned SHA-256 (ADR-3c99) and installs it in the toolset; on Windows a SwiftUI app using @State and #Preview compiles against the native SDK, recorded in the task log.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/92c84a8fe986@2d9d55f
    tree: scope/cc159d9eee2f
    criteria: 804e2be9a272
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 3
---

Found on 2026-12-20 building natively on Windows (TASK-805b): without OpenAppleMacrosServer, SwiftUI's @State fails with 'plugin for module SwiftUIMacros not found'. xtool publishes Linux builds only and no checksums, so the Swift implementation's download cannot be pinned by hash either: building it ourselves also answers the Linux side. Asked by the user: Windows and Linux, easy to redo for each new version.
