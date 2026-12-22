---
id: LOG-ecf80d1d7087
type: log
title: "Floor expected, an estimate: TASK-1d2a measured capture to arrival at 19-23 ms (+-10), so about 80"
created: 2026-12-22T23:06:08Z
author: worker-4ad9
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
about: TASK-4ad967deaf94
seq: 12
schema: 4
version: 1
---

 of the 105 ms are iOS's: touch delivered to the app, drawn, composed, captured. Even with 40 ms there (two frames and a bit), 40 + 20 encoding and link + 19 decoding and showing = about 80 ms: 60 looks out of reach with this path, and the fixes above should gain a few ms at the median, more at the maximum. What proves it: 'report to capture (iOS)' over 40 ms at the median with 'read to report sent' and 'last packet to stdout' under 2. What would refute it: a large 'read to report sent', or 'first to last packet' over 10 (a bit rate paced by the encoder: then --try bitrate).
