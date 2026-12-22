---
id: LOG-df4a66b29ee6
type: log
title: "Measured on the iPhone (iPhone16,1, iOS 27.3), USB from Windows, 2026-12-22. PERMISSIONS: camera"
created: 2026-12-22T14:19:40Z
author: seanl@sean-laptop
scope:
  - rust/crates/**
  - docs/**
about: TASK-240b5c7411a4
seq: 6
schema: 4
version: 1
---

 and microphone, asked once each; no local network prompt was reported. LATENCY, median: camera 1280x720 at 30/s 46 ms (836 frames, 1 run; 38 and 39 ms in two later runs), microphone 9 ms (4 runs), computer to loudspeaker about 163 ms by the clicks heard (8 of 20 within 1 ms of each other), iOS says about 170. The connection comes from 127.0.0.1; the port is refused from the network. BACKGROUND, app declaring nothing (1 run): on the home screen the camera and the microphone stop at once and iOS closes the connection within a second; the lock was not tried. BACKGROUND, with UIBackgroundModes audio (1 run of 95 s): the microphone has no gap over 0.5 s, on the home screen for 20 s and locked for 19 s; the camera stops in both and comes back by itself within 0.4 s of the app's return; the connection holds. LAUNCH: 6 failures in 9 with the first compote; with 20dc7ff and the app NOT rebuilt, 9 of 9 succeed and none had to try again, so the cause given in 20dc7ff is not proven. A free Apple account had no App ID left: the app ran as sh.compote.wintest. Not tried: longer than 20 s in the background, a call or another app taking the microphone, headphones, Linux, a rebuilt app.
