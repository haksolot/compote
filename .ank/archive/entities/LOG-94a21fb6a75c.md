---
id: LOG-94a21fb6a75c
type: log
title: "Verifier note: swift-test failed twice under ank with a segfault in swift-package itself"
created: 2026-12-18T21:55:01Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/**
  - swift/Sources/XKit/**
about: TASK-966f26e2b980
seq: 4
schema: 4
version: 1
---

 (swift-build planning, SWBUtil/Path.swift _enumerateAllComponents, 'Planning 1804 / 5272'), then passed on the third run; manual runs (including env -i) all passed. An intermittent toolchain crash, not a test failure.
