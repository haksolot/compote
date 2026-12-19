---
id: LOG-4f4137c82cea
type: log
title: "Reproduced at HEAD 1ce5f1b: swift build (my shell env) then .build/debug/compote --version printed"
created: 2026-12-19T00:08:31Z
author: claude-compote
scope:
  - swift/Package.swift
  - swift/Sources/CXKit/**
  - swift/Sources/XToolSupport/XTool+Version.swift
  - scripts/install.sh
about: TASK-a9ba2895b468
seq: 2
schema: 4
version: 1
---

 'commit a0a67ce…-dirty' (a0a67ce = 'Add compote doctor', older than the last Package.swift change 821a4c3). ~/.cache/org.swift.swiftpm/manifests/manifest.db holds 1323 entries, with version strings for 14 different commits. Experiment: COMPOTE_PROBE=$RANDOM swift build -> 'commit 1ce5f1b…-dirty' (correct); plain swift build right after -> 'commit a0a67ce…-dirty' again. So SwiftPM's manifest cache is keyed on the manifest contents and the environment, not on git state: Context.gitInformation is frozen at the first evaluation for a given (manifest, env). ank done's verifier runs with another env, which is why it sometimes showed a recent commit. Fix direction: install.sh passes XTOOL_VERSION computed from git (it enters the env, so the key changes per commit) and checks the built --version against git rev-parse HEAD.
