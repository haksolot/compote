---
id: LOG-4ffaafebad1c
type: log
title: Device check passed (Wi-Fi, release build, the human driving the compote-mirror window with the
created: 2026-12-19T14:22:10Z
author: claude-1d2a
scope:
  - rust/crates/compote-mirror/**
  - rust/Cargo.toml
about: TASK-f0978f61faac
seq: 6
schema: 4
version: 1
---

 PC's mouse and keyboard, after a lock/unlock seen by the session): opening an app (Settings) by a click, scrolling with the wheel and by dragging, typing through fcitx5 (text lines 'test', 'ok', 'qwe' in the trace, shown in Spotlight; the human typed 'bonjour' too), Backspace (key lines), Ctrl+Shift+H (button home) all work. Latency, --trace send time against window captures (~6.5/s, so +-150 ms): taps in the middle of the screen 95-450 ms (typically 200-350) over Wi-Fi; text keys harder to time this way (a one-letter change is below the capture-diff threshold). The decoder adds ~42 ms of that (measured offline); the rest is the device, the network and capture granularity; TASK-4ad9 owns getting it under 60 ms. One gesture fails: the swipe up from the bottom edge (home indicator) doesn't go home, also with mirror-stream drags sent directly from y 2530, 2559 (fast 100 ms, slow 800 ms) and 2560, while a swipe down from the top edge opens Notification Center: not a window-side fix, so it is TASK-c799 (unblocked). The criterion asks for home and lock shortcuts, which work. Session stopped cleanly (mirror-stopped 'end of input'), the iPhone left on its home screen.
