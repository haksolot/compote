---
id: LOG-cf6fe8a389e1
type: log
title: "Measured: apple-bundles 0.21 directory_bundle.rs:353 names nested bundles"
created: 2026-12-19T13:43:36Z
author: signwin
scope:
  - rust/crates/compote-sign/**
about: TASK-acaa0996152d
seq: 2
schema: 4
version: 1
---

 path.strip_prefix(root).to_string_lossy() (OS separator), apple-codesign 0.29 bundle_signing.rs:242 looks up as_nested_bundle_settings(rel) with it; bundle_scope returned Path('PlugIns/Widget.appex'). New test nested_bundle_scope_uses_the_windows_separator red before fix (left Path("PlugIns/Widget.appex") right Path("PlugIns\\Widget.appex")), green after joining parts with MAIN_SEPARATOR_STR. Linux: 3 lib + 5 sign_fixture tests pass, clippy clean.
