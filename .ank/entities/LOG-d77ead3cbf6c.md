---
id: LOG-d77ead3cbf6c
type: log
title: Seen on the iPhone (iOS 27.3, USB) through compote's mirror, 2026-12-23, one run, with the guard
created: 2026-12-23T14:22:19Z
author: orchestrator
scope:
  - rust/crates/compote/src/xcode/**
  - rust/crates/compote/src/build/**
about: TASK-b1f20b02b654
seq: 16
schema: 4
version: 1
---

 lifted in a local build only: main icon in light, dark, tinted and transparent; second icon in light, tinted and transparent, and in dark once it had a new name. Under its old name the dark one stayed the grid: iOS kept what an earlier build had failed to draw, although its alert and the closing animation showed the right icon. No crash report of iOS. Not tried: a restart to clear that, iPad, an icon with an image for each size and dark variants, the new macOS check. The guard is still in the repo.
