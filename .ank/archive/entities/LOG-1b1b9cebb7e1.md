---
id: LOG-1b1b9cebb7e1
type: log
title: "Automatic transfer to the watch starts without the Watch app: iPhone syslog right after the install"
created: 2026-12-19T11:13:12Z
author: claude-2cfa
scope:
  - rust/crates/compote-device/**
about: TASK-2cfa787defb3
seq: 6
schema: 4
version: 1
---

 shows appconduitd 'Finished placeholder install for XTL-3F3S2CJARV.dev.compote.watchhost.watchkitapp; enqueueing actual install', installd snapshotWKAppInCompanionAppID for the host, MIWatchKitAppSnapshot 'Failed to create home screen icon ... perhaps it doesn't have an icon?' (harmless, no icon in the experiment), then ACXServerInstallOperation 'Sending Hello' and 'Starting streaming zip stream'. The outcome line was not captured (the USB link dropped; 'compote-device --wifi syslog' printed nothing in 90 s while a Wi-Fi reinstall succeeded). Whether the app lands and launches on the watch has to be read on the watch by the human.
