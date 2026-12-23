---
id: LOG-698c4dbf8b6b
type: log
title: iPhone (iOS 27.3) over USB on Windows, release build of b9e0516, 2026-12-22, 1 run each, with an
created: 2026-12-22T22:27:31Z
author: orchestrator
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-c23fb3543d42
seq: 10
schema: 4
version: 1
---

 empty config that held only the USB pairing record. No terminal: refused, exit 1, names the device and --udid. Enter: refused, exit 1, nothing remembered. y: the mirror opens, the title starts with the device's name (landscape), 'used' is written; the next command asks nothing. The developer disk image was not checked: whether it was mounted before is unknown, so the question of ddi-mount and dev on a device without it is not seen on an iPhone. Not tried: Wi-Fi, Linux, macOS. Orchestrator's own run of the tests: 456 passed, 0 failed, 7 ignored.
