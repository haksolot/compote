---
id: LOG-1a0cea941d26
type: log
title: "State at hand-off (claim kept, as briefed): code in 892229f. Left for this task: (a) ADR-66f3 to"
created: 2026-12-21T19:51:23Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 6
schema: 4
version: 1
---

 accept or reject; if accepted, fetch the CRT and SDK pieces from Microsoft's servers pinned by the vsman SHA-256s, unpack them (toolchain/cab.rs and msi.rs already read their MSIs and cabinets; the CRT ones are VSIX zips) and pass INCLUDE and LIB in toolchain::windows::swift; (b) the fresh-account run (Sean's). Only copy of the toolchain kept: %LOCALAPPDATA%\sh.compote\swift-6.4.4 (3.0 GB); Sean's hand install under Programs\Swift untouched.
