---
id: LOG-f08d93a30a2d
type: log
title: Macros workflow run 50824705488 (main dd9c08c) built and published release oam-1.4.1 for
created: 2026-12-21T14:56:30Z
author: claude-oam
scope:
  - .github/workflows/**
  - scripts/**
  - rust/crates/compote/**
  - docs/**
about: TASK-05eacb2c038d
seq: 2
schema: 4
version: 1
---

 windows-x86_64, linux-x86_64, linux-aarch64 with SHA256SUMS; SHA256SUMS re-checked on the downloads; the Linux server is a static ELF (musl, Static Linux SDK), the Windows archive ships msvcp140/vcruntime140/vcruntime140_1 from VS redist. The three SHA-256s are pinned in sdk/macros.rs; the ignored test downloads_the_pinned_server downloads, checks, installs and runs this host's server (Windows, 1 run). HelloApp with @State, a Button and #Preview built natively on Windows, signed, installed on an iPhone and launched; Sean confirmed the counter increments (1 run).
