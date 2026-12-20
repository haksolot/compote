---
id: LOG-98dd2cdf7c7d
type: log
title: "Design: isideload 0.6.4 (default-features off, tokio-mt) for GrandSlam login and the QH65B2"
created: 2026-12-20T18:47:12Z
author: seanl@sean-laptop
scope:
  - rust/**
about: TASK-85fc3927b3f8
seq: 1
schema: 4
version: 1
---

 developer API; local Anisette served to it on a loopback anisette-v3 server (as compote-anisette's login example). Token in <config>/data/XTLAuthToken in Swift's Codable JSON, anisetteProviderID local-rust. Certificate through isideload's CertificateIdentity (key kept per Apple ID, reuses a matching cert by machine name, revokes only at the limit and after a prompt). App IDs XTL-<team>.<bundle> as Swift. Capabilities not handled in this first pass. On Windows the config dir is %APPDATA%\compote (build/sdk.rs aligned with compote-device). Blocker found: Anisette assets download exists only in Swift -> TASK-8de3.
