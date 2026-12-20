---
id: LOG-9c4d9bf5c42e
type: log
title: "Real run on Windows (laptop, release build, 4 decode threads, commit 926343c): compote sdk install"
created: 2026-12-20T20:36:46Z
author: claude-xip-sdk
scope:
  - rust/crates/compote/**
  - rust/Cargo.lock
about: TASK-d52a76e4e0da
seq: 2
schema: 4
version: 1
---

 Xcode_27.3.xip took 421 s wall (both passes 348 s, of which pass 1 ~45 s; then symlinks, toolset and removal of the previous 2 GB bundle). Peak disk: free space went from 28.37 GB to a minimum of 26.45 GB (1.92 GB, sampled every 2 s, 174 samples, with the previous bundle still present until the end) and ended at 28.34 GB. Peak RSS of compote ~230 MB. Bundle: 1.8 GB (du, hard links counted once; 2.0 GB counting each), 47723 files of which 9369 hard links, 14376 dirs, 8476 symlinks (all real symlinks, none copied, 0 dangling), 0 placeholder files left, 3829 hard-linked first members read from outside the SDK. Left out: 5569 MacOSX.sdk perl man pages with '::' in the name. Toolset: ld64.lld.exe, llvm-lib.exe, mimalloc.dll, mimalloc-redirect.dll hard-linked from Swift 6.4.4+Asserts. compote sdk status: slim, Xcode 27.3 (27C47), iphoneos27.3 (24C60). Limitation on Windows: no OpenAppleMacrosServer, so #Preview, @State and the other SwiftUI/Apple macros do not expand.
