---
id: LOG-a5f3068acaa4
type: log
title: compote fetch (2ee651b) tried on the iPhone from Windows with the companion test app, 1 run each,
created: 2026-12-22T14:28:17Z
author: seanl@sean-laptop
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-39635a28d3c8
seq: 10
schema: 4
version: 1
---

 2026-12-22: USB 8.0 s, Wi-Fi 21 s, 5 files each, the same SHA-256 as each other and as the copies made before by the example on Windows and on Debian; a second fetch to the same place fails with 'already exists' before it touches the app; --kept copies the .ipa and warns that the app was installed again since; --remove-kept removes it, then says there is nothing; --kept then says what to do. The criterion still misses: an app with frameworks or extensions, what a backup of the device does, the symbols, and compote fetch itself run on Linux (the example was). Not tried either: an App Store app, a locked iPhone, an app that crashes at launch, a large app.
