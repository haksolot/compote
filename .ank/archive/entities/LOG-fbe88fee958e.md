---
id: LOG-fbe88fee958e
type: log
title: "DDI is REQUIRED: after unmounting it (ImageMounter UnmountImage /System/Developer), RSD no longer"
created: 2026-12-19T11:29:55Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-1d2ac30cc990
seq: 4
schema: 4
version: 1
---

 advertises com.apple.coredevice.displayservice, over USB and Wi-Fi alike ('service not found'). Remounted with `compote-device ddi-mount --ddi ~/.cache/compote/ddi/iOS-27B52` (3 s) and the stream works again. So mirror-stream must ensure_ddi first, like launch. Other notes for TASK-d536/compote-mirror: the coded picture is 1184x2576 with no SPS conformance window; the last 16 rows are black padding, crop to streamConfig CustomWidth x CustomHeight (1184x2560; the iPhone 15 Pro panel is 1179x2556, so a few more pixels are padding too). The raw Annex B stream has no timing; `-f hevc` makes ffplay assume 25 fps, so a live viewer must play as frames arrive (ffplay -fflags nobuffer -framedrop, or decode-on-arrival in compote-mirror). Not tested: locked screen, orientation change, runs longer than 10 s. ffplay/ffmpeg are installed (/usr/sbin). The throwaway subcommands (mirror-probe, ddi-unmount) are removed before commit; code lives in the log only.
