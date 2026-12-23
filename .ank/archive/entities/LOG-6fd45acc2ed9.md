---
id: LOG-6fd45acc2ed9
type: log
title: "NOT VERIFIED: scripts/check-assets-car.sh has never run: main.m only passes clang -fsyntax-only"
created: 2026-12-23T10:38:08Z
author: worker-b1f2
scope:
  - rust/crates/compote/src/xcode/**
  - rust/crates/compote/src/build/**
about: TASK-b1f20b02b654
seq: 8
schema: 4
version: 1
---

 against the macOS and iOS SDKs. It is a step of the macOS job of ci.yml (macos-15, whose CoreUI is older than iOS 27's; exit 2 says it lacks a method). The orchestrator pushes, reads that run, and only then lifts the guard in Compiled::write. What Apple's files here cannot tell: no high contrast appearance (2, 3, 5), no color space 5, no orientation but 1, nine slices only in 2 macOS catalogs, no 'bvx-' frame, no CoreUI version 970 in the header; and nothing about how iOS draws them. The CoreUI read is that of Xcode 27.3's iPhoneOS AssetRuntime, not the phone's own binary; the stack matches it.
