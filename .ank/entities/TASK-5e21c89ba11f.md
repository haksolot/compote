---
id: TASK-5e21c89ba11f
type: task
slug: windows-an-ld64-lld-that-links-ios-apps-built-an
title: "Windows: an ld64.lld that links iOS apps, built and pinned by compote"
created: 2026-12-20T20:54:09Z
author: seanl@sean-laptop
status: done
scope:
  - .github/workflows/**
  - scripts/**
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  compote sdk install on Windows installs an ld64.lld that links arm64 iOS objects against Xcode 27.3's SDK: first the official LLVM release's lld is tested and the result logged; if it cannot, a CI workflow builds ld64.lld for windows-x86_64 from a pinned LLVM source and publishes it with its SHA-256, which compote checks (ADR-3c99); Xcode 27 .tbd files with arm64e.x1 targets are handled (rewritten at install or by the linker); a SwiftUI app built natively on Windows is installed and launched on an iPhone, recorded in the task log.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/92c84a8fe986@2d9d55f
    tree: scope/cc159d9eee2f
    criteria: a2f5ba5313ca
    verifier: rust-test@69cbd69fd05b
    via: verifier
    reused: local
    by: claude-oam
schema: 4
version: 3
---

Found on 2026-12-20 (TASK-805b): the ld64.lld shipped in Swift 6.4.4 for Windows (LLD 21.1.6) refuses every Apple object ('This version of lld does not support linking for platform iOS', same for macOS), and LLD 21's TextAPI rejects arm64e.x1-ios targets in Xcode 27's .tbd files ('unknown target'). User decisions: test the official LLVM lld first, then build our own if needed (preferred); try rewriting the .tbd files at SDK install.
