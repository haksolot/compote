---
id: TASK-d52a76e4e0da
type: task
slug: rust-compote-sdk-install-extracts-xcode-xip-nati
title: Rust compote sdk install extracts Xcode.xip natively on Linux, Windows and macOS
created: 2026-12-20T19:12:52Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/compote/**
  - rust/Cargo.lock
blocked_by: []
done_criteria: |
  compote sdk install <Xcode.xip> extracts in Rust (xar, pbzx, xz chunks, cpio), streaming and writing only the paths the Swift SDKBuilder keeps, into the darwin.xtoolsdk layout the Rust build reads (Xcode.app/Contents/Developer, toolset/bin with ld64.lld), on Linux, Windows and macOS; on Windows the toolset's ld64.lld comes from the installed Swift toolchain and symlinks are created as symlinks (Developer Mode) or copied when they cannot be; a run on Windows on Xcode_27.3.xip records in the task log the time, the peak disk used and the resulting size, and compote sdk status reports the installed SDK; each reader has unit tests.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/e95692a71993@9b40236
    tree: scope/0f1f2e60f44f
    criteria: f1bd2a4454c9
    verifier: rust-test@69cbd69fd05b
    via: verifier
    reused: local
    by: seanl@sean-laptop
schema: 4
version: 3
---

Needed to build iOS apps natively on Windows (TASK-805b route). Swift's SDKBuilder extracts the whole xip with unxip then filters; that needs the whole Xcode on disk. The Rust one filters while streaming. Xcode_27.3.xip (2 GB) is xar v1, Content = pbzx with 16 MiB chunks of xz.
