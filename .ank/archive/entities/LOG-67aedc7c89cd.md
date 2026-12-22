---
id: LOG-67aedc7c89cd
type: log
title: Measured on the iPhone (iOS 27.3) over USB on Windows, 2026-12-23, Calculator's 0 key, no touch
created: 2026-12-22T23:18:15Z
author: orchestrator
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
about: TASK-4ad967deaf94
seq: 15
schema: 4
version: 1
---

 missed, dxva2, medians in ms. New build (c6d0e9b), 40 touches: click to screen 128.8 (max 154.5): line read 0.5, report sent 0.3, report to capture (iOS) 99.1 (min 87.3), capture to first packet 10.7, first to last packet 0.3, stdout and received 0.3, decoded 16.1, presented 2.2; a fainter first sign of the key comes 17.6 before the picture counted. Build of b9e0516 right after, 40 touches: 127.8 (max 706.6). So the fixes gain nothing at the median; what they fix (video stopped during a gesture, a lost packet) this probe doesn't show. One --try at a time, 20 touches each, click to screen / report to capture: plain 130.3 / 96.5, bitrate=40000000 130.8 / 97.2, network=2 130.1 / 100.0, no LTR nor HTS:2 130.1 / 99.0, ack=off 123.9 / 95.1, control=0 126.0 / 95.5, plain 125.8 / 92.9: no difference beyond that of the two plain runs. Rare touches of 0.4 to 1.5 s in five of those seven runs, all inside iOS's part. The goal of 60 ms can't be met this way: iOS alone took 87 at its fastest. Not tried: another way to send the touch, another app than Calculator, Wi-Fi. The capture's date rests on the assumptions the probe's log entry states.
