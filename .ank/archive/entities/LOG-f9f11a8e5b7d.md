---
id: LOG-f9f11a8e5b7d
type: log
title: "Fix in 66284c8, no device. (1) Output '-threads 1': the last picture comes out. (2) Late = more"
created: 2026-12-22T16:36:32Z
author: worker-mirror-freeze
scope:
  - rust/crates/compote-mirror/**
  - docs/**
about: TASK-471ea481bf86
seq: 3
schema: 4
version: 1
---

 than 3 pictures wait AND the 4th newest-after-the-oldest has been there over 50 ms: a steady hold of 0 to 3, jitter and a still screen don't count. (3) A key picture not received is asked for again every 400 ms, from a timer too, also for a resize or the start; after 1 s the video set aside is fed whole. Real window, fake device 60/s with AUD, dxva2, 1184x2576, pictures shown of sent, before (77e0129) -> after: jitter 8/540 -> 462/540; heavy (60 Mbit/s, whole picture moving) 314/541 -> 509/541 and 461/541; device that ignores requests after the first 42/391 -> 339/391. 1 run each, except heavy after: 2. What is missing after is the start of the hardware decoder (about 1.5 s); past the first 120 pictures no request was made in the jitter and heavy runs, received to decoded median 12-13 ms, max 20. So on the heavy video dxva2 is not really late: it only held more. SOFTWARE decoding of the heavy video is really too slow here (about 15/s, measured on the version before the last change, 1 run). 67 tests pass; each of the three points seen red without its fix.
