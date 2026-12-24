---
id: LOG-ece29e256bb3
type: log
title: "Not verified: no app was run on a device (the criterion needs one per SDK); the Swift compote was"
created: 2026-12-23T03:54:31Z
author: worker-3b11
scope:
  - rust/crates/compote/**
about: TASK-3b11a30c5f79
seq: 3
schema: 4
version: 1
---

 not run: by reading, its install needs only a darwin-sdk-version.txt, but its stamp differs from epoch=6,builder=rust, so its setup would call a slim SDK out of date, and on Linux our toolset has no llvm-lib, which Swift uses for static libraries; Linux and macOS were not built (only space.rs type-checked for Linux); sdk build --arch for another processor, and sdk build from the xip itself, were not run. For TASK-6f12: a full SDK already holds WatchOS.platform; the slim list is slim_tree in sdk/filter.rs. Left out on purpose: compote sdk <path> without install, which Swift accepts.
