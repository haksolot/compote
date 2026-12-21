---
id: TASK-645d37fb89ef
type: task
slug: rust-compote-dev-run-simulator-on-macos
title: "Rust compote: dev run --simulator on macOS"
created: 2026-12-21T20:52:03Z
author: worker-e8dd
status: open
scope:
  - rust/crates/compote/**
blocked_by: []
done_criteria: |
  On macOS, compote dev run -s/--simulator builds the app for the iOS Simulator, installs and launches it there, as the Swift DevRunCommand does; elsewhere it says the simulator needs macOS. Verified in CI on macOS or on a Mac.
criteria_by: creator
schema: 4
version: 1
---

Found missing by TASK-e8dd (ADR-8f00). Swift: DevCommand.swift (explicitSimulator), the simulator path of AppRunner.swift. Swift's --watch (simulator hot reload, HotReloader.swift) is research TASK-5786; Rust's --watch is the device rebuild loop.
