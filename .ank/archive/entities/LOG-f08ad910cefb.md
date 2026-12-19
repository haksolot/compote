---
id: LOG-f08ad910cefb
type: log
title: "Coordinates: tap/drag take u16 0..65535 normalized over the whole screen, (0,0) top left. Mapping"
created: 2026-12-19T11:44:48Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-ba081af38a9b
seq: 3
schema: 4
version: 1
---

 from video pixels is x*65535/CustomWidth, y*65535/CustomHeight with the streamConfig size 1184x2560 (not the 2576 coded height): taps aimed from the video frame landed on the intended icon in every column (centre of the Kickstarter, X and Spotlight targets). Latency, measured as send start -> arrival of the first changed video frame (per-frame max luma difference, frames matched by byte offset to ffprobe pkt_pos), so including ~20 ms capture-to-host from TASK-1d2a: key press 52-75 ms (6 samples), tap (down, hold, up = 53 ms to send) 116 ms, drag first movement 158-168 ms (whole drag takes 650 ms to send), Home 393-413 ms (likely iOS waiting out a double-press). Keyboard caveat: HID sends key POSITIONS, interpreted through the iPhone's hardware-keyboard layout, here French AZERTY: 'hello compote' arrived as 'hello co,pote' and 'aqzwm 1' as 'qawz, &'. A {"text"} line in mirror-stream must map characters through the device's layout (or document that the device's hardware keyboard must be set to US).
