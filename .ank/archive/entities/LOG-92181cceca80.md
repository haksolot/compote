---
id: LOG-92181cceca80
type: log
title: Slice 1. The options of swift/Sources/XToolSupport at v0.1.0 compared with the Rust ones, every
created: 2026-12-24T09:47:09Z
author: worker-e8dd
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 6
schema: 4
version: 1
---

 line in rust/crates/compote/src/v0_1_0.rs. The 2026-12-21 table is out of date: all its PARTIAL and MISSING rows exist now, but dev build-server (TASK-f2cf) and --simulator (TASK-645d). 11 of the lines were still refused by the build of the morning, with clap's bare error: auth -u/-p/-m without login, sdk <path> without install, new --git, doctor --devices, dev -s/--simulator, dev build-server. They work now, the last two by saying what to do. The Swift binary was not run: its options were read in the source. On disk after v0.1.0, read in both sources, not tried on a real v0.1.0 directory: the SDK (darwin.xtoolsdk, same layout, full by default, so sdk update gives it the Rust tools), the org ID (data/CompoteOrgID) and the Wi-Fi records (devices/<udid>/remote-pairing.plist and last-address, same crate) are read as they are; the login is not, since it is bound to the Anisette identity of the Swift one, and compote says to run compote auth login. An App Store Connect key signed apps in 0.1.0 and does not here: a task of its own, not blocking, because every command says what to do. XTL_HTTP_PROXY and XTL_ANISETTE_PROVIDER=omnisette are no longer read: compote warns and names HTTPS_PROXY. compote | head: panicked 3 times out of 3 on Windows, now ends silently with 141, as SIGPIPE does.
