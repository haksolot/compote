---
id: TASK-00bd8a69ab7d
type: task
slug: compote-installs-a-watch-app-straight-on-the-pai
title: compote installs a watch app straight on the paired Apple Watch, for free accounts
created: 2026-12-24T09:35:28Z
author: orchestrator
status: done
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
blocked_by: []
done_criteria: |
  compote dev and compote install, for an app with a watch app on a free account, install the watch app on the one paired Apple Watch through the iPhone's companion proxy (ADR-9b78), after the iOS app; a watch-only app needs no iOS container on that way, or the log says why it does. The first time, compote says that it will write a trust record on the watch and asks, waits for the person's answer on the watch, and keeps the record with the other credentials, never in a log; when Developer Mode is off it says how to turn it on and sends nothing; a locked or restarting watch, a refused prompt, several watches and an iPhone unplugged midway each give one readable message, and every forward is stopped. A command makes the watch forget compote, and compote uninstall can remove the watch app. Tests run against a fake iPhone and watch; on a real watch, from Windows and from Linux, compote dev installs an app that opens, a second run updates it, and forgetting is verified, all recorded in the log with the versions. docs/ say how.
criteria_by: creator
method: tdd
proof:
  - type: commit
    ref: d71281c3
    criteria: 1cc8b3979f83
    via: submitted
schema: 4
version: 19
---

TASK-9edf proved the way on 2026-12-24 (Watch4,1, watchOS 10.6.2, iOS 27.3, Windows, free account). Its probe, compote-device's examples/watch_probe, holds the exchanges and a fake peer to start from, and goes once this task replaces it. Open questions: whether the pairing record needs the private key in the request, whether the tunnel over Wi-Fi works, and whether launching from the computer is possible.
