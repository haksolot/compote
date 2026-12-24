---
id: LOG-cfe2ecb82a2b
type: log
title: "Sean chose the slim SDK as the default (2026-12-23): sdk install and setup now write it, --full"
created: 2026-12-23T09:28:59Z
author: orchestrator
scope:
  - rust/crates/compote/**
about: TASK-3b11a30c5f79
seq: 5
schema: 4
version: 1
---

 keeps all of Xcode's developer files, --slim is still accepted, --full of a slim darwin.xtoolsdk is refused. Windows, one run: compote 300 passed, 0 failed, 5 ignored. Not tried: a real install with the new default, any app on a device.
