---
id: LOG-ac7a123dcc60
type: log
title: Design notes. Any app of the device can connect to another's loopback port, so the port alone would
created: 2026-12-22T12:38:05Z
author: worker-240b-companion
scope:
  - rust/crates/**
  - docs/**
about: TASK-240b5c7411a4
seq: 3
schema: 4
version: 1
---

 lend the companion's camera permission: hence a token per launch, passed as a launch argument, proved both ways by HMAC. Opened from the home screen the app has no token and does not listen. Mic uses AVAudioSinkNode, a tap gives 100 ms buffers at least. Swift 5 language mode in the app: in 6, closures called by AVFoundation on its own threads can trap on actor isolation. Expected from Apple's documentation, to be confirmed: camera and microphone prompts only, no local network prompt; camera interrupted in the background always, microphone kept only with the audio background mode.
