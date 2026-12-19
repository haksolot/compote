---
id: TASK-1d2ac30cc990
type: task
slug: mirror-feasibility-receive-the-iphone-screen-as
title: "Mirror feasibility: receive the iPhone screen as HEVC"
created: 2026-12-19T10:55:55Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  compote-device, driven through idevice's display_stream on an iPhone on iOS 27.3, receives the screen for 10 seconds over USB and over Wi-Fi and writes it as an Annex B .hevc file that ffplay -f hevc plays; the task log records the commands, whether the developer disk image must be mounted, the negotiated resolution, frame rate and bitrate, the latency observed, and the result, or why it can't work and what would be needed instead.
criteria_by: creator
proof:
  - type: commit
    ref: 23187022537f065abe32c18888ddb95d2d620a4f
    criteria: 0064928cf7d9
    via: submitted
schema: 4
version: 3
---

Experiment for ADR-58e9. Throwaway code is fine; the log is the deliverable. Device task: only one agent at a time uses the iPhone.
