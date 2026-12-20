---
id: LOG-a00f82cabd7d
type: log
title: "compote-device fetches the pinned DDI itself (ddi.rs, commit on this branch): ignored test"
created: 2026-12-20T19:31:18Z
author: seanl@sean-laptop
scope:
  - rust/**
about: TASK-85fc3927b3f8
seq: 3
schema: 4
version: 1
---

 downloads_the_pinned_image ran once on Windows, 3 files match their pins, a second ensure fetches nothing. Not verified through the CLI on a device without a mounted image (the iPhone already had it mounted, then dropped off USB: Windows listed no Apple device at all).
