---
id: LOG-ae21fe4352e5
type: log
title: Verified 2026-12-21 on Sean's iPhone (iOS 27.3, UDID 00008130-0010393A366A001C) over Wi-Fi only
created: 2026-12-21T20:12:51Z
author: worker-5dc4
scope:
  - rust/**
  - docs/**
  - rust/crates/compote-device/**
about: TASK-5dc4d62bd069
seq: 3
schema: 4
version: 1
---

 (not plugged in on USB), bundle sh.compote.wintest, Windows host, debug binary, compote dev --watch --network in an hc terminal, saves simulated with sed: cycle 1 launch, console showed WATCH-MARK v2 and the app's Logger lines; save v3: rebuilt in 1.72s, reinstalled, relaunched (new pid 28246), console showed WATCH-MARK v3; save with a type error: compiler error printed, 'Build failed. Waiting for changes...'; fix (v4) then a save (v5) 1.2 s later during the build: 'changed during the build: building again', one install, console showed WATCH-MARK v5 (pid 28252); Ctrl-C exit 0. Also seen: a locked phone makes launch fail with iOS's message, the loop keeps waiting; after the Wi-Fi tunnel closed (adapter closed), the next save reconnected and reinstalled. Not verified: USB transport, Linux and macOS (CI), console continuity observed with output during a build (by design, not seen with app output arriving mid-build).
