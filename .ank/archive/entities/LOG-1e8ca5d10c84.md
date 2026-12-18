---
id: LOG-1e8ca5d10c84
type: log
title: "Verified on iPhone 15 Pro iOS 27.3. Wi-Fi, cable unplugged: compote-device --wifi --host"
created: 2026-12-18T23:38:23Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/**
about: TASK-4a3494b91254
seq: 1
schema: 4
version: 1
---

 192.168.1.18:49152 apps returned the JSON list, and syslog streamed 1961 lines in 10 s. USB, through the Swift commands with the helper: compote logs --all-processes streamed 1172 lines in 6 s; logs --env dev followed Hello; a bad app name lists the installed apps; crashes --env dev showed the last Hello report; dev --env dev installed, launched, showed print() and Logger lines and the button taps. Found and fixed: children of Foundation Process inherit blocked SIGINT/SIGTERM (compote-device now unblocks them at start; DeviceHelper.stop falls back to SIGKILL), and DeviceHelper.run ignored task cancellation, so Ctrl-C in compote dev left it running: it now sends SIGINT, which launch takes as detach. After the fix, SIGINT ends compote dev at once and no compote-device is left. Note: iOS stops advertising _remotepairing over mDNS while the iPhone sleeps, but it still answers at its IP; TASK-578b should remember the last address.
