---
id: LOG-80bbb97a7e2e
type: log
title: "Choices and differences from Swift: git through the git CLI only when present, reported otherwise,"
created: 2026-12-21T15:45:00Z
author: worker-9fc5
scope:
  - rust/**
about: TASK-9fc553cb3783
seq: 4
schema: 4
version: 1
---

 exactly the Swift behaviour (ADR-4d50: compote needs nothing beside it; a git crate such as gix would add a large dependency for git init alone). No .bsp/.sourcekit-lsp file from new: the Rust compote has no dev build-server, and a .bsp pointing at it would break editors. Setup does not skip the SDK on macOS as Swift does, since the Rust build always uses darwin.xtoolsdk. An App Store Connect key is reported as a failure by doctor (Rust does not sign with one; token::saved refuses it). Anisette is always local in Rust, so no remote-provider warning; its download is ~215 MB. Doctor adds Windows usbmuxd (TCP 127.0.0.1:27015 or USBMUXD_SOCKET_ADDRESS), an SDK linker check, and devices via compote-device devices --transport usb + info (lockdown session; info now prints DeveloperModeStatus). Prerequisite installs are a hook in setup::prerequisites for TASK-a8cd/TASK-5f31. Not verified: Linux and macOS runs; the Devices section with a device: usbmuxd listed none (compote-device devices returned []), so locked/untrusted/developer-mode paths are covered by unit tests only; setup's interactive login and Xcode.xip prompt (not run, login and SDK present).
