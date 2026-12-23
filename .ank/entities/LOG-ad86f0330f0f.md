---
id: LOG-ad86f0330f0f
type: log
title: "Cause, reproduced without a device (the demo's executable in the fake debugserver): lldb 6.4.4"
created: 2026-12-23T10:38:04Z
author: worker-3d44
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-178b35acb814
seq: 1
schema: 4
version: 1
---

 finds an SDK by itself only on a Mac; on Windows it takes the SDKROOT variable, which is the Windows SDK, hence 'Could not import Swift standard library'. target.sdk-path is enough to find the SDK. Then two more: (a) lldb compiles the SDK's .swiftinterface files again, because the names in the module cache hold a hash that differs from the compiler's, and the lldb of the +Asserts toolchain dies there on a SIL ownership check of the standard library ('Found ownership error'). A directory of links to the build's .swiftmodule files without the hash, in target.swift-module-search-paths, is taken as it is. (b) compote's Xcode builds don't give the linker -add_ast_path, so the executable names no Swift module: 'Couldn't realize Swift AST type of self'. The directories of the project's modules in the same setting solve it. SDKROOT must not be the iOS SDK: lldb then opens a context per module that ignores target settings, and dies as in (a).
