---
id: LOG-99dd3ebf4a2b
type: log
title: ADR-66f3 implemented (ab6f00e). Pieces, from VisualStudio.vsman (channel 17.14) with Microsoft's
created: 2026-12-21T20:40:16Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 8
schema: 4
version: 1
---

 SHA-256: VSIX Microsoft.VC.14.44.17.14.CRT.Headers.base and CRT.x64.Store.base (headers; msvcrt/vcruntime/oldnames/msvcprt x64 import libs, same bytes as Build Tools 14.44 lib/x64), and 9 Windows SDK 10.0.26100 MSIs with 15 external cabinets for Include/{ucrt,um,shared,winrt} and Lib/{ucrt,um}/x64. 26 files, about 113 MB downloaded, 571 MB and 4318 files unpacked into %LOCALAPPDATA%\sh.compote\msvc-14.44.35207-sdk-10.0.26100.0; install took 30 s (1 run). The manifest's size of the two VSIX is not the served size (2,128,977 vs 2,116,223; 28,032,384 vs 27,596,908): sizes are pinned as served, hashes as published. Licence links shown before consent: Build Tools https://go.microsoft.com/fwlink/?LinkId=2179911 (needs a VS licence, Community counts), Windows SDK https://learn.microsoft.com/legal/windows-sdk/license. Consent: prompt at a terminal, or --accept-msvc-license, or COMPOTE_ACCEPT_MSVC_LICENSE=1 (docs/configuration.md); without it and without a terminal, setup downloaded nothing and named Build Tools (1 run). Found on the way: INCLUDE and LIB are not enough once a manifest imports Foundation: Swift's Clang importer maps its ucrt and WinSDK module maps into the Windows SDK it finds from -windows-sdk-root/-windows-sdk-version or else the registry, never from the environment ('missing required modules: _complex, ucrt'); compote passes them with -Xbuild-tools-swiftc to swift build and swift package, which reaches manifests, macros and plugins and not the iOS targets. WinSDK's module map needs winrt/roapi.h, hence the winrt cabinets.
