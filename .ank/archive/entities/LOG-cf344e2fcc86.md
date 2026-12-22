---
id: LOG-cf344e2fcc86
type: log
title: "Refuted: feeding ffmpeg again without the key picture (smeared) does not unfreeze. ffmpeg 8.1.1"
created: 2026-12-22T16:34:01Z
author: worker-mirror-freeze
scope:
  - rust/crates/compote-mirror/**
  - docs/**
about: TASK-471ea481bf86
seq: 2
schema: 4
version: 1
---

 dxva2, fake device that ignores every request: 'Could not find ref with POC', 'Error constructing the frame RPS', 15 pictures out of 390 (1 run). So the video set aside while waiting is kept, and fed whole if the key picture doesn't come: the references are there.
