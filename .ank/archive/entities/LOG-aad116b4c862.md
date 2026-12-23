---
id: LOG-aad116b4c862
type: log
title: "Where the time goes: for each of iOS's libraries lldb reads the header and the symbol table, then"
created: 2026-12-23T10:55:59Z
author: worker-3d44
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-a96e5281952f
seq: 1
schema: 4
version: 1
---

 the names one by one through its cache of 512-byte lines, each an exchange with the device; the level 'minimal' skips the symbols, so the Swift runtime's are missing too. What was done: (1) the proxy (compote-device/src/debug/memory.rs) answers reads of the code and the symbols of the shared cache's libraries itself, from 64 KiB blocks it reads from debugserver, and keeps them in <cache>/debug/<shared cache UUID>.libraries, by address without the slide. It knows the ranges from jGetLoadedDynamicLibrariesInfos and takes only libraries with libSystem's slide; data is never kept. The last 3 files stay, 1 GiB at most each; a block has a checksum, a file cut short is repaired, a second debugger at the same time reads from the device. (2) lldb's cache lines are of 16 KiB, a page of iOS. (3) lldb's own index of symbols is on, in <cache>/debug/index; lldb drops what wasn't used for 7 days. The load level stays complete, so a crash should keep its Swift line. The proxy takes SupportedCompressions out of qSupported, or it couldn't read the answers.
