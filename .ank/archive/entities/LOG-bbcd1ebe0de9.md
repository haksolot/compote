---
id: LOG-bbcd1ebe0de9
type: log
title: "Two holes a short timeout would open in compote, by reading: (1) the audio stream started first"
created: 2026-12-23T00:41:10Z
author: worker-b590
scope:
  - rust/crates/compote-device/**
about: TASK-b59061530879
seq: 3
schema: 4
version: 1
---

 never gets any RTCP, and its packets pile up unread in an unbounded queue; (2) the video's reports go only once an RTP packet gave the port, but a locked iPhone with its screen off sends RTCP sender reports only (LOG-7bc417352d43), so it would hear nothing and give up. Otherwise the reports are on a timer, whatever the screen shows: RR+SDES every 1 s, RCTL every 50 ms. (3) A video start that fails leaves the audio session running: no stop was sent.
