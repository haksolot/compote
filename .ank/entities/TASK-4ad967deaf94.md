---
id: TASK-4ad967deaf94
type: task
slug: mirror-latency-under-60-ms-from-click-to-screen
title: "Mirror latency: under 60 ms from click to screen over USB"
created: 2026-12-19T11:35:32Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
blocked_by: [TASK-f0978f61faac]
done_criteria: |
  compote-mirror --latency-probe taps a point on the device and measures, over at least 50 samples, the time from the click to the first decoded frame showing the change, broken down into input sent, frame received, decoded and presented; on the real iPhone on iOS 27.3 the median is under 60 ms over USB and under 100 ms over Wi-Fi, with the decoder in low-delay mode (no frame threading), hardware decoding used when available and software otherwise, and frames presented as soon as decoded with late frames dropped; the task log records the measurements before and after each change, the GPU and decoder used, and the frame rate asked and obtained.
criteria_by: creator
schema: 4
version: 12
---

The user chose the ambitious target (2026-12-19). TASK-1d2a measured about 20 ms capture to reception over USB and 26 ms over Wi-Fi, about 45 fps of 60 asked; the rest of the budget is on our side. If 60 ms proves out of reach on this hardware, release with the measured floor and its cause.
