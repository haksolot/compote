---
id: LOG-42d5a79a4ecf
type: log
title: "Licences checked (2026-12-21). Swift for Windows/Linux: Apache 2.0 with Runtime Library Exception,"
created: 2026-12-21T19:27:09Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 2
schema: 4
version: 1
---

 downloaded from swift.org; the Runtimes MSI carries the VC++ redistributable DLLs (vcruntime140, msvcp140), which Microsoft lets apps redistribute. Windows SDK 10.0.26100 (sdk_license.rtf): 'install and use any number of copies ... to design, develop and test your programs that run on a Microsoft operating system' -> fetching it for the user from Microsoft is allowed. MSVC C runtime (VS 2022 Build Tools licence, LinkId=2179911, 'Diagnostic Build Tools' terms, March 2024): 'Use of the software requires a valid license to one of the Visual Studio Products', except for building OSI-licensed Open Source Dependencies; VS Community counts but is limited to individuals, OSS and small organisations. So the CRT (vcruntime headers, msvcrt.lib, vcruntime.lib, oldnames.lib) cannot be had legally without a Visual Studio licence: not implemented, proposed as ADR-66f3 (fetch from Microsoft's servers, pinned by the SHA-256 the VS manifest publishes, only after the user confirms a VS licence; alternative: keep Build Tools as a prerequisite). No open-source replacement: Swift's Windows module maps name the MSVC headers, swapping mingw-w64 in would be a workaround. Pieces located in VisualStudio.vsman 17.14.38010.16: Microsoft.VC.14.44.17.14.CRT.Headers.base (2.1 MB vsix), CRT.x64.Desktop.base (52 MB vsix), Win11SDK_10.0.26100 MSIs (Desktop Headers x86/x64, Desktop Libs x64, Universal CRT Headers Libraries and Sources, Store Apps Headers/Libs) with external cabinets.
