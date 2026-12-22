---
id: LOG-bc712dfbc875
type: log
title: "STATE at stop, 2026-12-22 (the laptop is to be turned off). DONE: all the code, commit 28ac822 on"
created: 2026-12-22T17:35:27Z
author: seanl@sean-laptop
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/src/mirror/**
  - docs/**
about: TASK-b13346238815
seq: 8
schema: 4
version: 1
---

 task/mirror-landscape; it compiles, tests, clippy and fmt passed on it; nothing uncommitted but this log. NOT DONE: nothing was tried on the iPhone, so the criterion is not met; the release build of compote-device was cut before its end, so target/release may hold no compote-device.exe (compote-mirror.exe there is of this code). LEARNED: see the three entries before this one (design and direction, figures, the 10 checks on the iPhone). NEXT: 1. build, in rust/ under Git Bash: export LIBCLANG_PATH='C:/Users/seanl/AppData/Local/Programs/Swift/Toolchains/6.4.4+Asserts/usr/bin'; cargo build --release -p compote-device -p compote-mirror -j 4. 2. the orchestrator, iPhone over USB and unlocked: target/release/compote-mirror.exe --udid <UDID of Sean's iPhone> --trace, then the 10 checks; if a landscape picture is upside down, swap landscape-left and landscape-right in Turn::of (compote-mirror/src/turn.rs) and in Geometry::on_panel (compote-device/src/mirror/geometry.rs), with their tests, and run cargo test -p compote-device -p compote-mirror -j 4. 3. record the result here, merge --no-ff into ank/airdrop, close. Without an iPhone, the made-up device: python C:/Users/seanl/Documents/Projects/compote-wt/tmp/mirror-landscape/claude/s/864541392986/scratchpad/drive.py <absolute path of compote-mirror.exe> (13 s, one window; fake.py, fake.cmd and k.h265 beside it, drive2.py for a video turned by the device); that folder is temporary.
