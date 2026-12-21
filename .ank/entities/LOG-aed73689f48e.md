---
id: LOG-aed73689f48e
type: log
title: "Measured on this laptop (Windows 11, 2026-12-21), compote built from task/5f31 (debug): (1) compote"
created: 2026-12-21T19:49:55Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 5
schema: 4
version: 1
---

 setup, run twice: downloads the two containers by HTTP Range (653 + 546 MB), checks both SHA-256, unpacks bld/cli/ide.noasserts, rtl.amd64 and windows (x64 SDK) into %LOCALAPPDATA%\sh.compote\swift-6.4.4 (3.0 GB): 3 min 50 s and 4 min 31 s. First run lacked the IDE package: swift-package.exe then fails with Windows error 14001 (side-by-side), its manifest needing the FoundationXML and swiftRegexBuilder assemblies that only ide.noasserts.msi puts in usr/bin; added, the stamp now names the packages so an older install is redone. (2) With SDKROOT, LIBCLANG_PATH and COMPOTE_SWIFT unset and every Programs\Swift directory off PATH (no swift on PATH): compote doctor reports Swift 6.4.4; compote new WinTest --bundle-id sh.compote.wintest then compote dev build builds WinTest.app (2 runs, first 2 min 33 s cold); the -v log names only sh.compote\swift-6.4.4 toolchain and platform paths, none under Programs\Swift. Not yet without Visual Studio: the same log shows clang finding VS 2022 Build Tools (MSVC 14.44 lib/x64) and Windows Kits 10.0.26100 by itself, which ADR-66f3 (proposed) decides. Not done: a fresh Windows account (Sean's), installing and launching on the iPhone, any Linux run (CI only).
