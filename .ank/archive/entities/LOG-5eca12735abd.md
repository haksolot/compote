---
id: LOG-5eca12735abd
type: log
title: "ffplay latency (t1y's request), measured end to end: a JSON tap is sent to stdin, the ffplay window"
created: 2026-12-19T12:54:57Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-d53693646cfa
seq: 9
schema: 4
version: 1
---

 is captured with grim every 50-250 ms, and the delay is the first capture where the picture changes (it includes the iPhone's own reaction, ~0.1 s). Action: a tap on the Spotlight pill, then home. (a) ffplay -fflags nobuffer -flags low_delay -framedrop -f hevc - : 4.5 s at 5 s into the session, more than 8 s (no change within the window) after ~75 s: lag grows, as the human saw. Raw HEVC has no timestamps, ffplay plays at an assumed 25 fps while the iPhone sends 60 (500 frames in 8 s), so its queue grows. (b) t1y's line, + -probesize 32 -analyzeduration 0 -sync ext: ffplay decodes but never opens a window (no clock to sync to): unusable. (c) ffplay -fflags nobuffer -flags low_delay -framedrop -probesize 32 -analyzeduration 0 -vf setpts=0 -f hevc - : 0.19 s at the start and 0.38 s after ~75 s (capture spacing ~0.25 s): no drift. setpts=0 shows each frame as soon as it is decoded. Recommended line for the README/SPEC example: (c). Found on the way: with -fflags nobuffer ffplay discards what it reads while probing, the first keyframe included; the iPhone sends keyframes only on request, so the window never appeared ('Could not find ref with POC'). Fix: mirror-stream asks for a second keyframe 1 s after mirror-started. Also: outlet now resumes at the VPS (sps::Scan.vps, unit-tested red then green). Slow-consumer check: a consumer that read nothing for 12 s; the session went on (a bad stdin line got its mirror-input-error during the stall), printed 'The output is falling behind: dropping video until the next keyframe.', and the bytes written decode with no error (746 frames). Wi-Fi (--wifi --host 192.168.1.18): mirror-started 1184x2560 portrait, ffplay (c) shows the screen, the scripted tap {"tap":[454,1520]} opened the App Store (frame checked), shown in ffplay 0.42 s after the tap. A stray tap during the latency trials landed on Slack (page 1 instead of page 2 of the home screen); nothing was typed, home was pressed right after.
