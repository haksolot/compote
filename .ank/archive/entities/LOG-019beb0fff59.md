---
id: LOG-019beb0fff59
type: log
title: "Sean changed the goal on 2026-12-23: from 60 ms click to screen over USB and 100 over Wi-Fi, to 35"
created: 2026-12-22T23:28:54Z
author: orchestrator
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
about: TASK-4ad967deaf94
seq: 21
schema: 4
version: 1
---

 ms added by compote and the way back over USB, since iOS alone takes 95 to 99. Met: with the merged build, 80 touches in three plain runs (40, 20, 20), the medians of the steps outside iOS add up to about 30, 30 and 28 ms (input 0.8, capture to first packet 11, decoding 14 to 17, the rest under 3). Wi-Fi was never measured and is no longer asked for.
