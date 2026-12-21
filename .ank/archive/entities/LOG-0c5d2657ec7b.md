---
id: LOG-0c5d2657ec7b
type: log
title: "Rust had no 'compote dev' run (only dev build/sign), so this task adds it: dev / dev run builds,"
created: 2026-12-21T20:12:49Z
author: worker-5dc4
scope:
  - rust/**
  - docs/**
  - rust/crates/compote-device/**
about: TASK-5dc4d62bd069
seq: 2
schema: 4
version: 1
---

 signs (devsign split into prepare + Signer::sign so --watch asks Apple once), installs (new Link::install in compote-device, USB and Wi-Fi) and launches with AppRunner (now returns RunEnd). Watcher: notify 8 (inotify/ReadDirectoryChangesW/FSEvents behind one API, pure Rust, nothing to install per ADR-4d50, builds on the three OSes per ADR-594c; most used crate for this, and cargo-watch/watchexec use it). Events filtered (compote/, hidden dirs, editor swap files), batched until 300 ms quiet; saves during a build are drained afterwards and trigger one more build instead of installing a stale app. The previous console keeps running during the build and through a failed one; Ctrl-C exits 0.
