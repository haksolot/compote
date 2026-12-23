---
id: LOG-54cfb61e6a4e
type: log
title: On this PC (Swift 6.4.4 for Windows, asserts toolchain, LLD 23.1.7) one SwiftUI file with @State, a
created: 2026-12-23T22:38:43Z
author: worker-6f12
scope:
  - rust/crates/compote/**
about: TASK-6f12f6a6b966
seq: 4
schema: 4
version: 1
---

 Button and WKInterfaceDevice compiles and links for arm64_32-apple-watchos10.0 and arm64-apple-watchos10.0 with the extracted SDK. LC_BUILD_VERSION: platform 4, sdk 27.3, minos 10.0 for arm64_32 but 26.0 for arm64, raised by the compiler: arm64 watches start at watchOS 26. First compile of each architecture 4 to 5 min (1 run each), nearly all spent building the SDK's modules from .swiftinterface files; cached afterwards.
