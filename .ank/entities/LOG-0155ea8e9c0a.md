---
id: LOG-0155ea8e9c0a
type: log
title: "Way chosen: (a) read the Xcode project in Rust, compile with swiftc/clang/ld64.lld directly,"
created: 2026-12-23T00:35:34Z
author: worker-b08c
scope:
  - rust/crates/compote/**
about: TASK-b08c7e77fd0f
seq: 2
schema: 4
version: 1
---

 SwiftPM only for packages (proposed ADR, reasons there). Against generating a SwiftPM package per target: SwiftPM refuses sources outside the package directory, mixed Swift/Objective-C targets, bridging headers and per-file flags. Against swift-build: only DLLs in the 6.4.4 toolchain (22 MB, no service executable), the Swift compote links the fork xtool-org/swift-build in process; one try of 'swift build --build-system swiftbuild --triple arm64-apple-ios' on Windows stopped on a missing libtool.
