---
id: TASK-4ad967deaf94
type: task
slug: mirror-latency-under-60-ms-from-click-to-screen
title: "Mirror latency: under 35 ms added by compote over USB"
created: 2026-12-19T11:35:32Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
blocked_by: [TASK-f0978f61faac]
done_criteria: |
  compote-mirror --latency-probe taps a point on the device and measures, over at least 50 samples in all, the time from the click to the first decoded frame showing the change, broken down into input sent, the device's own part (report to capture), the way back, decoded and presented; on the real iPhone on iOS 27.3 over USB, what compote and the way back add, everything but the device's own part, is under 35 ms at the median, with the decoder in low-delay mode (no frame threading), hardware decoding used when available and software otherwise, and frames presented as soon as decoded with late frames dropped; the task log records the measurements before and after the changes, the decoder used, and the frame rate asked and obtained.
criteria_by: creator
proof:
  - type: commit
    ref: "17e1808"
    criteria: d319cb47bb75
    via: submitted
schema: 4
version: 16
---

The user chose the ambitious target (2026-12-19). TASK-1d2a measured about 20 ms capture to reception over USB and 26 ms over Wi-Fi, about 45 fps of 60 asked; the rest of the budget is on our side. If 60 ms proves out of reach on this hardware, release with the measured floor and its cause.
