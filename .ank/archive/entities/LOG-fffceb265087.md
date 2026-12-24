---
id: LOG-fffceb265087
type: log
title: "Watch4,1 on watchOS 10.6.2, iOS 27.3, USB, Windows, code d71281c3: five updates in a row, versions"
created: 2026-12-24T12:38:45Z
author: orchestrator
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-00bd8a69ab7d
seq: 9
schema: 4
version: 1
---

 B to F, each with another watch binary, a little over a minute apart. All five passed at the first try, in 32, 31, 34, 32 and 33 s. In each the iPhone's own install began and failed, its state was noted, and only then did compote install. No new crash report, forwards closed. Sean saw version F and the count still at 17: the data survived all five. Before this code, three updates took 36 s, failed after 208 s, and took 83 s. Five passes don't prove that the 298 s wait can't come back.
