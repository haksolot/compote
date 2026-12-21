---
id: LOG-20ba067f7ff4
type: log
title: "2026-12-20, 1 run each: LLVM 23.1.7's official ld64.lld.exe"
created: 2026-12-20T22:14:05Z
author: seanl@sean-laptop
scope:
  - .github/workflows/**
  - scripts/**
  - rust/crates/compote/**
  - docs/**
about: TASK-5e21c89ba11f
seq: 2
schema: 4
version: 1
---

 (clang+llvm-23.1.7-x86_64-pc-windows-msvc.tar.zst, 275,136,225 bytes, SHA-256 525654af41500b4ead89a02f1657d23fc1351ffb3950a936155fd19bf77c5322; lld.exe imports only Windows system DLLs) knows arm64e.x1 and links against the untouched Xcode 27.3 iPhoneOS.sdk: no .tbd rewrite needed. With it as toolset/bin/ld64.lld.exe, compote dev build of a SwiftUI app (WindowGroup + Text, no macros) succeeds natively in 15 s with Swift 6.4.4 (needs SDKROOT and the Swift runtime's usr/bin on PATH, which a shell opened before the Swift install lacks); signed by compote dev sign, installed and launched by compote-device: pid 25070, still running after 15 s. The zstd frame needs window_log_max 31 to decode.
