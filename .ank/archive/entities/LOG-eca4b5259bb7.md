---
id: LOG-eca4b5259bb7
type: log
title: USB transport verified 2026-12-22 on Sean's iPhone (iOS 27.3), Windows host, debug build of
created: 2026-12-22T10:08:58Z
author: seanl@sean-laptop
scope:
  - rust/**
  - docs/**
  - rust/crates/compote-device/**
about: TASK-5dc4d62bd069
seq: 5
schema: 4
version: 1
---

 task/3013 + task/e8dd (same rust/ tree as dfcd838), 1 run: compote dev --watch --usb, saves made with sed: v1 launched and its Logger line shown; save v2 rebuilt (2.32 s), reinstalled, relaunched, line shown; a save with a type error printed the compiler error and 'Build failed. Waiting for changes...'; the fix rebuilt (2.50 s), reinstalled and relaunched, v3 shown. Stopped by killing the process, Ctrl-C not tried.
