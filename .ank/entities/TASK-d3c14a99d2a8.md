---
id: TASK-d3c14a99d2a8
type: task
slug: watch-apps-get-their-icon-asset-catalogs-and-met
title: Watch apps get their icon, asset catalogs and Metal shaders
created: 2026-12-23T22:58:15Z
author: worker-6f12
status: open
scope:
  - rust/crates/compote/src/build/**
  - docs/configuration.md
blocked_by: [TASK-2d4173be358c]
done_criteria: |
  compote dev build compiles, for watchOS, the icon of a watch app (watch.iconPath, by default the app's iconPath as SPEC-70e5 says), the asset catalogs of its resources and of the packages it links, and their Metal shaders; the Assets.car is compared with one that actool wrote for watchOS, and the icon is seen on a real watch before the refusals of TASK-2d41 are removed; docs/configuration.md says so.
criteria_by: creator
schema: 4
version: 1
---

TASK-2d41 refuses these by name: src/build/assets and src/build/shaders.rs write for iOS alone, and a malformed file can crash system services on a device. An app's iconPath only gives a warning today, and the watch app is built without icon.
