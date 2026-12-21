---
id: LOG-b6de0d117c9f
type: log
title: OpenAppleMacros v1.4.1 = commit b29af51df1f1d6d4168c73955ad247ca1d1866ad, MIT, swift-syntax 604.0.0
created: 2026-12-21T12:47:02Z
author: claude-oam
scope:
  - .github/workflows/**
  - scripts/**
  - rust/crates/compote/**
  - docs/**
about: TASK-05eacb2c038d
seq: 1
schema: 4
version: 1
---

 pinned by Package.resolved (050f1a34). Server is one executable merging FoundationModelsMacros, PreviewsMacros, SwiftUIMacros; speaks the compiler plugin protocol on stdio via swift-syntax's CompilerPluginMessageListener and answers loadPluginLibrary by module name. Built natively on Windows 11 with Swift 6.4.4: swift build -c release --static-swift-stdlib -j 2, 849 s (1 run); exe 52 MB, 12.4 MB after llvm-strip; imports no Swift DLL, only system DLLs plus VCRUNTIME140.dll and MSVCP140.dll; exits 0 on empty stdin. On Windows swiftc wants the stub <Module>.dll in the external plugin directory: with lib<Module>.so it fails 'plugin for module SwiftUIMacros not found' (1 run), with SwiftUIMacros.dll etc. HelloApp with @State counter, Button and #Preview built with compote dev build (Rust release binary) to an arm64 Mach-O executable referencing SwiftUI.State._makeStorage (2 runs).
