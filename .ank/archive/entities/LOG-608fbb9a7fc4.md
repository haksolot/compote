---
id: LOG-608fbb9a7fc4
type: log
title: "Also fixed: stdio forwarding now flushes each chunk (tokio::io::copy only flushed at EOF, so output"
created: 2026-12-18T20:57:59Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
about: TASK-4fe6863e9a1d
seq: 5
schema: 4
version: 1
---

 was lost when the process was killed). Consequences for the next tasks: wifi enable must create a Remote Pairing record over USB (not only EnableWifiConnections); discovery should browse _remotepairing._tcp and match the paired device by identifier/authTag (PeerDevice::validate_auth_tag with the record's alt_irk), not by MAC; crashreportmover flush has no tunnel shim, so over Wi-Fi reports are listed without a flush.
