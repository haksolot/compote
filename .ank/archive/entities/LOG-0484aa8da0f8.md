---
id: LOG-0484aa8da0f8
type: log
title: Slim SDK installed for real from Xcode_27.3.xip with the new default, over the former one,
created: 2026-12-23T11:38:31Z
author: orchestrator
scope:
  - rust/crates/compote/**
about: TASK-3b11a30c5f79
seq: 7
schema: 4
version: 1
---

 2026-12-23: 436 s (debug build, one run). A SwiftPM app built from nothing with it (243 s, most of it the SDK's Swift modules) ran on the iPhone, under the debugger. Left: an app run with a --full SDK, with sdk update, and with one of sdk build.
