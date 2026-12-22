---
id: LOG-9eefd32354d3
type: log
title: "Waits on a picture's way back, by reading the code. Ours, removed: one write+flush per RTP packet"
created: 2026-12-22T23:06:01Z
author: worker-4ad9
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
about: TASK-4ad967deaf94
seq: 10
schema: 4
version: 1
---

 through tokio's blocking threads, cut again at each 0x0A by std's line buffer (b514004); a gesture that sleeps (tap 50 ms, drag 300, button) stopped the video and later input (097bcaa; the probe sends raw touches, so not in the 105 ms); the 50 ms control report skipped when a tick came early (02e33b6; its effect on the encoder is not known); a lost packet held all video until 128 others came, now 2 picture ends then a keyframe is asked for (d795c4b; a possible cause of the 673 ms maximum, not proven). Left on purpose: a slice is written when its last fragment is there (hevc.rs), since the decoder needs it whole; the AUD goes with the marker. No jitter buffer.
