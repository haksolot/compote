---
id: LOG-2dee4e682b58
type: log
title: Windows, 2026-12-24, one run each, debug build of 3c5ea95d, trial SDKs in a config of their own
created: 2026-12-24T08:38:42Z
author: orchestrator
scope:
  - rust/crates/compote/**
about: TASK-3b11a30c5f79
seq: 9
schema: 4
version: 1
---

 from Xcode_27.3.xip. install --full 672 s; the assets demo built with it in 118 s (empty cache). Its stamp set back to epoch=5 with a stray file in the toolset: sdk update wrote epoch=6 and a clean toolset in under 1 s, and the demo built in 64 s. sdk build from that SDK's Xcode.app 234 s, install of the result 271 s (slim, with watchOS), the demo built in 292 s. The three apps were signed, installed over USB and opened on the iPhone (iOS 27.3), no crash report within 6 s of each. Not verified: --arch for another processor, sdk build from the xip itself, Linux and macOS.
