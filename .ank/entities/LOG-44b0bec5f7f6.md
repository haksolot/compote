---
id: LOG-44b0bec5f7f6
type: log
title: "Measured without Visual Studio in the environment (2026-12-21, debug build of ab6f00e): env without"
created: 2026-12-21T20:40:25Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 9
schema: 4
version: 1
---

 SDKROOT, LIBCLANG_PATH, COMPOTE_SWIFT, INCLUDE, LIB, LIBPATH or any VS variable, and no Swift hand install, Visual Studio or Windows Kits directory on PATH. compote doctor --no-devices: Swift 6.4.4 and 'MSVC 14.44.35207 and Windows SDK 10.0.26100.0 (from Microsoft, installed by compote)'. compote new + compote dev build -v of a SwiftUI app: exit 0, 2 runs (2m26s; 2m19s with 'import Foundation' added to Package.swift); the -v logs hold no path under Microsoft Visual Studio, Program Files (x86) or Programs\Swift. Since -v does not show what the linker reads through LIB, checked directly in the same environment: clang -v -nostartfiles -fms-runtime-lib=dll with lld-link -verbose, and swiftc (import Foundation, -windows-sdk-root to compote's dir) with -Xlinker -verbose: both linked and ran; every include dir and every .lib read came from compote's cache (msvcrt, vcruntime, ucrt, kernel32, ...), 0 from Visual Studio or Program Files (x86). Without -windows-sdk-root the swiftc case fails on the ucrt module. Not verified: a machine where Visual Studio Build Tools was never installed (Sean's fresh-account test; Build Tools stay installed here and clang could still find them through the Setup COM API if a variable were missing); C targets linked statically (/MT, libcmt) are not covered: only the DLL C runtime is fetched. iPhone: not connected, so no install or launch was done.
