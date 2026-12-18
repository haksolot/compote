---
id: TASK-2f07ffdd09df
type: task
slug: verify-iconpath-infopath-and-entitlementspath-on
title: Verify iconPath, infoPath and entitlementsPath on a real project
created: 2026-12-18T20:46:47Z
author: haksolot@omarchy
status: open
scope:
  - swift/Sources/XToolSupport/**
  - docs/**
blocked_by: []
done_criteria: |
  A sample project using iconPath, infoPath and entitlementsPath builds, installs and runs on the user's iPhone with the icon shown on the Home Screen, the Info.plist keys present and the entitlements in the signature (checked with the installed app's info); any bug found has its own task; docs/configuration.md matches the behaviour.
criteria_by: creator
verify: [swift-test]
schema: 4
version: 1
---
