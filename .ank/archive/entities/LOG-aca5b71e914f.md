---
id: LOG-aca5b71e914f
type: log
title: "Windows, 2026-12-24, one run each: compote 333 passed, 0 failed, 7 ignored. The assets demo's"
created: 2026-12-23T23:11:50Z
author: orchestrator
scope:
  - rust/crates/compote/src/xcode/generate.rs
about: TASK-d049d7367d38
seq: 1
schema: 4
version: 1
---

 package, turned into an Xcode project and built by compote through its workspace, gives the same Assets.car bytes and the same icon and accent color keys in Info.plist as compote dev build of the package. Installed on an iPhone (iOS 27.3) and opened, no crash report. Not verified: the project in Xcode. Known limit: an icon that is in the package's own catalogs, not in compote.yml's resources, is not named in the generated project, since those are known only once built.
