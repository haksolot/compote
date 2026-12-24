---
id: LOG-fce746529d3c
type: log
title: Steps 6 to 9 of the trial plan, 2026-12-24, Windows, no Mac, iPhone on USB (iOS 27.3), Watch4,1 on
created: 2026-12-24T09:35:08Z
author: orchestrator
scope:
  - rust/crates/compote-device/**
about: TASK-9edfb912c46f
seq: 13
schema: 4
version: 1
---

 watchOS 10.6.2, free account. Step 6: the Developer Mode setting was there after the pairing, reveal not needed; Sean turned it on and the watch restarted. A session right after the restart timed out at StartSession (10 s); the next, once Sean had unlocked the watch, read DeveloperModeStatus true. Step 7: a small SwiftUI app (dev.compote.watchhost and .watchkitapp, arm64_32 min 10.0 and arm64 min 26.0) built with compote dev build and an SDK installed apart with watchOS (302 s; build 800 s, cold module cache), signed with compote dev sign --watch-udid: both App IDs of TASK-2cfa and the watch were registered already, 0 new App IDs. Step 8, one try: the watch .app alone (283003 bytes) streamed to com.apple.streaming_zip_conduit through companion_proxy: every stage to InstallComplete, no error 111, and the Lookup lists it. Step 9: Sean opened it on the watch and its button counts; no trust prompt reported. It has no icon (TASK-d3c1). ANSWER: yes, a free-profile watch app installs and launches on watchOS 10.6.2 without a Mac, by a lockdown pairing with the watch through the iPhone over USB, not by RemotePairing. Steps: pair (person accepts on the watch), Developer Mode by hand, sign for the watch's UDID, stream the watch .app. Not tried: unpair, uninstall, reveal, Wi-Fi, Linux, an app whose iPhone half isn't installed being updated, another watch. A report AccessoryCrash appeared on the iPhone at 10:17, before the install and like one of 2026-12-22; its content was not read.
