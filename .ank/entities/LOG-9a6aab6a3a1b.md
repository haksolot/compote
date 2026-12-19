---
id: LOG-9a6aab6a3a1b
type: log
title: "Ran watchsign on the assembled bundle: watch 00008006-001C685622A1002E registered as device class"
created: 2026-12-19T11:07:53Z
author: claude-2cfa
scope:
  - rust/crates/compote-device/**
about: TASK-2cfa787defb3
seq: 4
schema: 4
version: 1
---

 APPLE_WATCH (platform IOS, accepted by the free team); App IDs XTL-3F3S2CJARV.dev.compote.watchhost and XTL-3F3S2CJARV.dev.compote.watchhost.watchkitapp created (2 of the 10 per 7 days). Both profiles (iosAppDevelopment, Platform [iOS, xrOS, visionOS], expiry 7 days) list ProvisionedDevices [00008006-001C685622A1002E (watch), 00008130-0010393A366A001C (iPhone)] and entitlements application-identifier 3F3S2CJARV.<id>, keychain-access-groups [3F3S2CJARV.*], get-task-allow true, com.apple.developer.team-identifier 3F3S2CJARV. First install, 'compote-device install WatchHost.app' over USB (iOS 27.3): upload fine, installd stops at 80% with 'Application verification failed: This device has reached the maximum number of installed apps using a free developer profile' (already installed: dev.haksolot.Twidget, dev.haksolot.Hello.dev, dev.haksolot.Hello). The free-account 3-app limit counts the host; whether the embedded watch app counts as a 4th is the next question.
