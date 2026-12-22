---
id: LOG-e6d9ca3514b5
type: log
title: "Plan. App (rust/crates/compote-device/examples/companion): BSD socket bound to 127.0.0.1, listening"
created: 2026-12-22T12:15:58Z
author: worker-240b-companion
scope:
  - rust/crates/**
  - docs/**
about: TASK-240b5c7411a4
seq: 1
schema: 4
version: 1
---

 only when compote launched it with a one-time token (launch argument), HMAC challenge both ways; camera AVCaptureSession -> VideoToolbox H.264; microphone AVAudioEngine sink node -> PCM S16; speaker AVAudioPlayerNode; the computer pings every 500 ms, the app stops everything when the connection ends or 5 s pass without a word. Mic is not in the capture session, so that the camera's background interruption does not take it along. Two builds: default, and --env background (UIBackgroundModes audio). Computer: compote companion (USB only), clocks compared NTP-style (best round trip of the last 10 s), reports latency median/p95/max, stalls and app events with times; writes files only when named. Tests: fake app over an in-memory stream. Not run on the iPhone here.
