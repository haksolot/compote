---
id: TASK-4a7fb1a832a1
type: task
slug: re-sign-installed-apps-before-the-7-day-expiry
title: Re-sign installed apps before the 7-day expiry
created: 2026-12-18T20:46:49Z
author: haksolot@omarchy
status: in_progress
scope:
  - swift/Sources/XToolSupport/**
  - rust/**
  - docs/**
blocked_by: []
done_criteria: |
  compote refresh re-signs and reinstalls the apps compote installed whose profile expires within a day (free accounts), from their last build, without rebuilding; it can run unattended (documented systemd user timer example); verified by refreshing the user's Hello.
criteria_by: creator
verify: [swift-test]
schema: 4
version: 2
---
