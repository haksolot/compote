---
id: TASK-a55b78baa8ee
type: task
slug: launch-logs-crashes-debug-and-uninstall-find-an
title: launch, logs, crashes, debug and uninstall find an app signed under another App ID
created: 2026-12-23T11:38:41Z
author: orchestrator
status: open
scope:
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  When compote signed sh.a.b under the App ID x.y.z on a device, compote launch, logs, crashes, debug, fetch and uninstall take sh.a.b, or the project's app by default, and reach the app installed as x.y.z, saying so; tests cover it without a device.
criteria_by: creator
schema: 4
version: 1
---

Seen on 2026-12-23: after dev run --app-id dev.haksolot.Hello, 'compote launch sh.compote.appidtrial' says no installed app matches.
