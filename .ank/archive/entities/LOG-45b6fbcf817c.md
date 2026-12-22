---
id: LOG-45b6fbcf817c
type: log
title: "DDI mount verified on Linux, 2026-12-22 (WSL2 Debian 13, no usbmuxd): iPhone restarted by compote"
created: 2026-12-22T11:56:23Z
author: seanl@sean-laptop
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-26e364663a42
seq: 9
schema: 4
version: 1
---

 reboot, ddi-status 'not mounted', launch downloaded and mounted the image and started the app (pid 530), ddi-status 'mounted' (1 run). Every point of the criterion has now been seen on the iPhone on both systems; a native Linux host was not tried.
