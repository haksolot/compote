---
id: TASK-b08c7e77fd0f
type: task
slug: rust-compote-xcode-projects-dev-build-run-scheme
title: "Rust compote: Xcode projects: dev build/run --scheme and dev generate-xcode-project"
created: 2026-12-21T20:52:02Z
author: worker-e8dd
status: done
scope:
  - rust/crates/compote/**
blocked_by: []
done_criteria: |
  compote dev build and dev run take --scheme and build an Xcode project (.xcodeproj/.xcworkspace with a scheme, as compote.yml's scheme key) as the Swift implementation does, and compote dev generate-xcode-project writes the Xcode project of a SwiftPM-based compote project; both verified on a device with an Xcode-project app. If the Xcode build goes through swift-build, the macOS-only tools it calls (strip, bitcode_strip, actool, codesign, derq, the swiftc wrapper: what the hidden Swift _emulate command does, swift/Sources/XToolSupport/EmulatedTools*.swift) are emulated by the Rust binary; _emulate itself is not a user subcommand and counts for TASK-e8dd only through this task.
criteria_by: creator
proof:
  - type: commit
    ref: b7f6f8ca
    criteria: aeb3a6e66a30
    via: submitted
schema: 4
version: 10
---

Found missing by TASK-e8dd (ADR-8f00). Swift: DevCommand.swift (DevXcodeCommand, --scheme), SwiftPMBuildDescriber+XcodeProject.swift, XcodeBuildDescriber.swift, the XcodeProjects, XcodePIFConversion and XPIF modules.
