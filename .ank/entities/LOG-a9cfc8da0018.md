---
id: LOG-a9cfc8da0018
type: log
title: "NOT CHECKED about the bundle written here: no device, no Apple tool (codesign, actool, App Store"
created: 2026-12-23T23:19:49Z
author: worker-6f12
scope:
  - rust/crates/compote/**
  - docs/configuration.md
about: TASK-2d4173be358c
seq: 12
schema: 4
version: 1
---

 validation) and no comparison with a bundle Xcode made. In particular: the compiled stub instead of Apple's, UILaunchScreen, UIDeviceFamily and orientation keys left in the container, WKWatchOnly beside the companion key, the arm64 slice at minos 26.0 beside MinimumOSVersion 10.0, a fat binary with 16 KB alignment for arm64_32. Try it on a watch only with the crash reports read after the first launch.
