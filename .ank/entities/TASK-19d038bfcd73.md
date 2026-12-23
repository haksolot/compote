---
id: TASK-19d038bfcd73
type: task
slug: asset-catalogs-data-sets-and-custom-symbols
title: "Asset catalogs: data sets and custom symbols"
created: 2026-12-23T02:07:58Z
author: worker-b1f2
status: open
scope:
  - rust/crates/compote/src/build/assets/**
blocked_by: []
done_criteria: |
  A catalog with a data set and a custom SF Symbol (.symbolset) builds, and NSDataAsset and Image(_:bundle:) show them on the iPhone.
criteria_by: creator
schema: 4
version: 1
---

Both stop the build with their path today (TASK-b1f2). Seen in Xcode's own catalogs: a symbol has a layout 1017 'SVG ' record at part 59 per weight and size (key attributes 25, 26 and 27), beside drawn layers.
