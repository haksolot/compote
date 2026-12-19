---
id: LOG-6fda1ed5f7db
type: log
title: "Without an active stream: `hid-probe --no-stream` connects the same two HID services fine and every"
created: 2026-12-19T11:51:39Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-ba081af38a9b
seq: 4
schema: 4
version: 1
---

 send returns Ok (no error to detect), and getmediastreamserverstatus reports {sessions: [], running: false}. Opened Hacker News with the stream, stopped it (stopmediastream stopAll), then sent Home with no stream: 22.2 s and 20+ s after the stop it was dropped (still in Hacker News on the next stream); 3.2 s, 10.2 s and 15.2 s after the stop it WAS applied (home screen). So dtuhidd's gate stays open roughly 15-22 s after the last stream stops, and HID sent with no stream ever started is silently dropped. Consequence for mirror-stream: input must only be accepted while the stream is up; there is no error to report otherwise.
