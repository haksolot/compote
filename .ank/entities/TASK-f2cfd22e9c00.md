---
id: TASK-f2cfd22e9c00
type: task
slug: rust-compote-dev-build-server-for-sourcekit-lsp
title: "Rust compote: dev build-server for sourcekit-lsp, and the buildServer.json of new"
created: 2026-12-21T20:52:01Z
author: worker-e8dd
status: open
scope:
  - rust/crates/compote/**
blocked_by: []
done_criteria: |
  compote dev build-server (options --triple and --scheme, as the Swift DevBSPCommand) serves the Build Server Protocol to sourcekit-lsp for a project made by compote new, which writes buildServer.json pointing at it as the Swift NewCommand does; completion and diagnostics of the app's sources work in VS Code on Linux and Windows against the installed Darwin SDK.
criteria_by: creator
schema: 4
version: 1
---

Found missing by TASK-e8dd (ADR-8f00: Rust becomes the default binary only when it covers every Swift subcommand). Swift: swift/Sources/XToolSupport/DevBSPCommand.swift, XToolBuildServer.swift (374 lines, wraps swift-build's build server, needs Swift 6.4), BSPCommandTransport.swift, LSPConfig.swift.
