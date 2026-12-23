---
id: LOG-3f2c41cd12d5
type: log
title: "What lldb 21.1.6 on Windows needs, each seen here: process connect needs --plugin gdb-remote (else"
created: 2026-12-23T02:36:58Z
author: worker-3d44
scope:
  - rust/crates/compote-device/**
  - docs/**
  - rust/crates/compote/**
about: TASK-3d44814e167e
seq: 4
schema: 4
version: 1
---

 'remote connections are not supported'); target create takes the executable, not the .app; in lldb-dap an alias of command source loses its argument, a regex command doesn't; attachCommands runs it. Source lines come from the .o files the debug map names (in compote/.compote-tmp), a Swift breakpoint of the demo resolves with no device. The Swift toolchain's ld64.lld links no iOS app, the test uses the SDK's. A fake debugserver (debug/fake.rs) has the real lldb and lldb-dap connect, break by file and line, read a variable, give the backtrace, step and detach.
