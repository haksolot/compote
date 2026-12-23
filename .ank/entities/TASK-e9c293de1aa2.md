---
id: TASK-e9c293de1aa2
type: task
slug: asset-catalogs-pdf-images
title: "Asset catalogs: PDF images"
created: 2026-12-23T02:07:57Z
author: worker-b1f2
status: open
scope:
  - rust/crates/compote/src/build/assets/**
blocked_by: []
done_criteria: |
  A catalog whose image set holds a PDF, as designers export them, builds on Windows and Linux with a pure Rust renderer, and the image shows on the iPhone at the right size; a PDF that can't be drawn stops the build with its path.
criteria_by: creator
schema: 4
version: 1
---

Today a PDF stops the build and says to export SVG or PNG (TASK-b1f2). The crate hayro renders PDF in Rust: check its licence and what it leaves out. Apple's catalogs keep the PDF beside the bitmaps: layout 9, 'PDF ', part 42 when the vector is preserved.
