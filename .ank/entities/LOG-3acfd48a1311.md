---
id: LOG-3acfd48a1311
type: log
title: "On the iPhone (iOS 27.3, USB), 2026-12-23, with the guard lifted in a local build only. One icon:"
created: 2026-12-23T13:18:08Z
author: orchestrator
scope:
  - rust/crates/compote/src/xcode/**
  - rust/crates/compote/src/build/**
about: TASK-b1f20b02b654
seq: 12
schema: 4
version: 1
---

 installed, shown. Xcode project demo with dark, tinted and an alternate icon: shown, and Sean switched the home screen to dark and tinted. No crash report of iOS in any trial. Then a defect, cause unknown: the home screen shows the generic grid for AssetsDemo, while the closing animation of the app shows the right icon. SpringBoard gives the grid too (springboardservices getIconPNGData; Settings gives its own icon). It stays after an uninstall and a fresh install, for the package demo and for the Xcode demo that was shown before, whose icon renditions, PNG files and icon keys are the same bytes. So not the package build, not an overwritten install. Not tried: back to the light home screen, the one-icon app again, a restart, another bundle ID. The guard stays until this is settled.
