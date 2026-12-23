---
id: TASK-b55f273ede7d
type: task
slug: rust-compote-dynamic-libraries-binary-frameworks
title: "Rust compote: dynamic libraries, binary frameworks and plugins of packages in Xcode projects"
created: 2026-12-23T01:12:29Z
author: worker-b08c
status: open
scope:
  - rust/crates/compote/src/xcode/**
blocked_by: []
done_criteria: |
  A made-up Xcode project whose packages have a dynamic product and a binary XCFramework builds with both embedded and signed, and a build tool plugin on an Xcode target runs or stops the build with its name.
criteria_by: creator
schema: 4
version: 1
---

Today each of the three stops the build with its name (src/xcode/packages.rs).
