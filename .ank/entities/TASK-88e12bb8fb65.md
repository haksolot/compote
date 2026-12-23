---
id: TASK-88e12bb8fb65
type: task
slug: generated-swift-symbols-for-the-catalogs-of-swif
title: Generated Swift symbols for the catalogs of Swift packages
created: 2026-12-23T02:07:59Z
author: worker-b1f2
status: open
scope:
  - rust/crates/compote/src/build/**
blocked_by: []
done_criteria: |
  In a Swift package built with compote, Image(.logo) and Color(.brand) compile for a catalog in a target's resources, as they do in Xcode, and the sources of the package are not changed.
criteria_by: creator
schema: 4
version: 1
---

TASK-b1f2 generates them for Xcode projects only: SwiftPM's native build system has no step where compote can add a source to a target of the user's. build::assets::symbols already writes the SWIFT_PACKAGE branch.
