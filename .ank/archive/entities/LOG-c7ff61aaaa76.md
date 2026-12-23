---
id: LOG-c7ff61aaaa76
type: log
title: First end-to-end build, hello project (iOS app + SwiftUI watch app, deploymentTarget 10.0),
created: 2026-12-23T23:11:04Z
author: worker-6f12
scope:
  - rust/crates/compote/**
  - docs/configuration.md
about: TASK-2d4173be358c
seq: 7
schema: 4
version: 1
---

 Windows: 541 s with empty watch module caches (arm64_32 308 s, arm64 212 s, iOS cached), 13.6 s again with nothing changed (1 run each). Hello.app/Watch/HelloWatch.app (246 KB): one executable with arm64_32 (minos 10.0) and arm64 (minos 26.0), platform 4, both slices signed ad hoc, their signatures inside their slices; Info.plist WKApplication, WKCompanionAppBundleIdentifier com.example.hello, UIDeviceFamily [4], MinimumOSVersion 10.0, WatchOS; the four files of the watch app are sealed in the iOS app's CodeResources.
