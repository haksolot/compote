---
id: LOG-b2ce3dde82c4
type: log
title: "State after commits 7943ff0d and f02c4951. Fixed: one SISM record per idiom at scale 1, u32 index."
created: 2026-12-23T10:38:03Z
author: worker-b1f2
scope:
  - rust/crates/compote/src/xcode/**
  - rust/crates/compote/src/build/**
about: TASK-b1f20b02b654
seq: 7
schema: 4
version: 1
---

 check.rs reads each Assets.car back before it is written; its rules hold for 25 actool catalogs of iOS apps (ignored test, files not in the repo; two more, thinned or of an old tool, were left out). Other differences from Apple's files, fixed although no crash was tied to them: blocks not aligned on 16, no free list after the BOM index, block count one too high, bitmaps split otherwise, system color space 0x102. Other aborts read in CoreUI, now covered by check.rs: a key of 22 attributes or more, wrong signature of a color, icon sizes, JPEG or bitmap format, wrong lengths. Swift compote: AssetKit writes no part 218 record, and iconImageWithName returns nil without one, so this abort is not reachable there (read in the code, not tried); its BOM container has the same missing free list. Tests: 302 passed, 0 failed, 7 ignored, 1 run on Windows.
