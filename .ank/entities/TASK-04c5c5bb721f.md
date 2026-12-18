---
id: TASK-04c5c5bb721f
type: task
slug: compile-asset-catalogs-on-linux
title: Compile asset catalogs on Linux
created: 2026-12-18T20:46:48Z
author: haksolot@omarchy
status: open
scope:
  - swift/Sources/**
  - docs/**
blocked_by: []
done_criteria: |
  An app with an Assets.xcassets (app icon set, colour sets, image sets) builds on Linux and the compiled Assets.car is used at runtime on the user's iPhone (icon shown, Color("Accent") and Image("logo") load); the approach (see xtool #502) is recorded in the task body.
criteria_by: creator
verify: [swift-test]
schema: 4
version: 1
---
