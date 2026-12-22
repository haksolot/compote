---
id: LOG-8304c10dfb9e
type: log
title: First figures on the iPhone (iOS 27.3) over USB on Windows, 2026-12-22, release build of b9e0516,
created: 2026-12-22T22:39:09Z
author: orchestrator
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
about: TASK-4ad967deaf94
seq: 7
schema: 4
version: 1
---

 Calculator launched first, its 0 key (0.38,0.88), 1 run of 50 touches, 0 missed, in ms, median / p90 / min / max: click to screen 124.8 / 150.1 / 110.5 / 688.5; input to picture received 104.8 / 124.9 / 91.0 / 672.8; received to decoded 17.0 / 19.4 / 9.5 / 39.7; decoded to presented 2.2 / 2.6 / 1.0 / 3.1. Decoder dxva2; 54.4 frames a second decoded and presented, 60 asked. One reading of the PC's load before: 85 %. The goal of 60 ms is not met: 105 of the 125 ms pass between the line sent to compote-device and the first bytes of the picture, so decoding and showing are not where to look. Not split yet: compote-device's own input path, iOS reacting to the touch, its encoder, the way back. Not measured: Wi-Fi.
