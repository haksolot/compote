---
id: LOG-e778012f5afd
type: log
title: "Built and checked without the device (commit 6652a6f). compote-mirror: 36 unit tests, each seen red"
created: 2026-12-19T13:22:13Z
author: claude-1d2a
scope:
  - rust/crates/compote-mirror/**
  - rust/Cargo.toml
about: TASK-f0978f61faac
seq: 4
schema: 4
version: 1
---

 first except the trivially-green 'nothing found' cases: annexb (VPS found across chunk boundaries), geometry (letterbox fit, window->video pixels, clamping), pointer (mouse -> touch down/move/up, dedup, cancel on focus loss; wheel -> a finger that drags and lifts after 150 ms idle or at the edge), keys (text, special keys, AltGr/Option text, shortcuts Ctrl+Shift+H home, Ctrl+L lock, Ctrl+Up/Down volume, Ctrl+R keyframe; other shortcuts send nothing), events (@compote parser), decoder (ffmpeg arguments carry the latency rules), paint (blit with letterbox, nearest-scale while the decoder restarts), device (mirror-stream argv). Workspace: cargo build --locked, cargo test --locked (15 + 98 + 36), clippy --workspace --all-targets and fmt clean. winit/softbuffer use dlopen for X11/Wayland: no system library at build time (pkg-config only feeds a hint and warns when absent), so the 3-OS CI should hold. End to end with a fake compote-device (a script that loops a real iPhone recording at 60 fps, emits mirror-started, logs stdin, replays the keyframe on request): window opens (app id compote-mirror), title follows mirror-started, the picture is shown letterboxed with its aspect kept (captured with grim), no decode error over a loop, the decoder asks for a keyframe once its size is known; when mirror-stream dies the window closes in ~0.1 s with 'compote-device exited without saying why' (exit 1); a missing ffmpeg gives a clear error. Bugs found and fixed this way: ffmpeg -version run from a background process stopped on the terminal (stdin now null); ffmpeg complained of broken pipes at exit (killed before its pipes close, and the feeder thread is joined); the mirror-stopped reason arrived after the event loop ended (the stderr reader now returns it). Not checked without the device: closing the window by its button (the compositor's dispatcher couldn't be scripted safely), real input, rotation, latency on the device. The device part of the criterion (open an app, scroll, type, latency) is waiting for the iPhone, which t1y gave to other agents.
