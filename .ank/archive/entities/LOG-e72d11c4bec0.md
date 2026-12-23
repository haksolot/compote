---
id: LOG-e72d11c4bec0
type: log
title: "Done without a device (commit b70a8fa): timeout 20 s asked for both streams (--try timeout=N,"
created: 2026-12-23T00:46:39Z
author: worker-b590
scope:
  - rust/crates/compote-device/**
about: TASK-b59061530879
seq: 4
schema: 4
version: 1
---

 audio-timeout=N to compare); RR+SDES every second to both, from the first packet of any kind; the audio stream is read. Mark 'mirror-open' in the device's folder, locked by the process that shows the mirror and written before the start: a killed compote-device leaves it, unlocked, and the next compote command that opens the device (usb_device, remote_tunnel) stops the mirror and says so, 5 s at most. A lost link: over Wi-Fi at once if paired, 12 s at most. 'compote devices' over USB doesn't clean up. No memory: another computer. Tests: 227 + 2 + 87 passed, clippy and fmt clean, 1 run; both_streams_ask... seen red (3600) without the fix. Not verified, only the iPhone can: that timeout sets RTCPTimeoutInterval, that it takes 20, that the audio stream sends packets when nothing plays (else it gets no report, and may end after 20 s: then --try audio-timeout=3600), that stopmediastream over a second tunnel ends the first's session.
