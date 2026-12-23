---
id: LOG-faa8566f2cd4
type: log
title: "Open question on SPEC-70e5, for Sean: a watchOnly app gets both WKWatchOnly and"
created: 2026-12-23T22:59:02Z
author: worker-6f12
scope:
  - rust/crates/compote/**
  - docs/configuration.md
about: TASK-2d4173be358c
seq: 6
schema: 4
version: 1
---

 WKCompanionAppBundleIdentifier, as the spec's text says. A search summary of Apple's forum (thread 726134, which I could not open: HTTP 429) quotes a refusal of a bundle with both, and Apple's page on WKWatchOnly says such an app has 'no related iOS app'. To settle before TASK-e970 puts a watch-only app on a watch: likely the spec should leave the companion key out when watchOnly. The code follows the spec as written; it is one insert in build/watch.rs, plan().
