---
id: LOG-3cdb2ea6708d
type: log
title: "compote dev --watch on the same devices, code d71281c3, 1 run: first install passes on both. A save"
created: 2026-12-24T12:46:58Z
author: orchestrator
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-00bd8a69ab7d
seq: 11
schema: 4
version: 1
---

 of the iOS app alone: relaunched after 19 s, the watch app kept, and the iPhone logs that it skips the watch app already installed, the first time an unchanged hash was seen. A save of the watch app: 31 s, installed at the first try after the iPhone's own install failed. Ctrl-C while it watched for changes ended it; how fast was not measured. No new crash report, no forward left. Not tried: Ctrl-C during a transfer to the watch.
