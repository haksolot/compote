---
id: LOG-05d6a23b0aa5
type: log
title: "CI run 50494577624 on 3eb? (task/sign-windows): Rust ubuntu-24.04, macos-15, windows-2025 success;"
created: 2026-12-19T13:53:10Z
author: signwin
scope:
  - rust/crates/compote-sign/**
about: TASK-acaa0996152d
seq: 3
schema: 4
version: 1
---

 on windows-2025 signs_an_app_and_its_extension ok and both nested_bundle_scope tests ok. Swift x86_64 failed in HelperLogsTests.cancellingTheReaderStopsTheHelper (pid file /tmp/helper-*.pid missing after 1.06 s, NSCocoaErrorDomain 260), Swift aarch64 green; diff touches only rust/crates/compote-sign, so unrelated, looks like a timing flake.
