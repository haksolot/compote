---
id: TASK-8de3aaefd3ca
type: task
slug: rust-compote-anisette-downloads-the-apple-assets
title: Rust compote-anisette downloads the Apple assets from the restore image
created: 2026-12-20T18:11:31Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/compote-anisette/**
  - rust/Cargo.lock
blocked_by: []
done_criteria: |
  compote-anisette fetches the seven pinned Apple assets from the pinned macOS restore image by HTTP range requests (zip member, AEA decryption, APFS, dyld shared cache, kernel collection), as swift-anisette's AssetInstaller does, verifies each against profile.json and writes it to the shared cache; a run on Windows into an empty cache fetches all seven and the task log records the bytes downloaded and the time taken; each format reader has unit tests.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/e95692a71993@9b40236
    tree: scope/bb0b664e5073
    criteria: a13d4bc5b74f
    verifier: rust-test@69cbd69fd05b
    via: verifier
    reused: local
    by: seanl@sean-laptop
schema: 4
version: 3
---

Discovered while porting the Apple login to Rust (TASK-85fc) on Windows: Anisette::load() needs the assets, and only the Swift compote downloads them today, which does not run on Windows. Port of swift/Vendor/swift-anisette/Sources/Anisette/Assets (about 2300 lines). Nothing is downloaded whole: the restore image is 25 GB, only the needed blocks are read.
