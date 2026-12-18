---
id: LOG-2ff5eef8f923
type: log
title: "Route that works: Remote Pairing (what Xcode uses). 1) Pair once over USB: lockdown service"
created: 2026-12-18T20:57:56Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
about: TASK-4fe6863e9a1d
seq: 3
schema: 4
version: 1
---

 com.apple.dt.remotepairingdeviced.lockdown -> RemotePairingClient.connect with fixed code 000000 (idevice panics on an empty code: range end index 6, remote_pairing/mod.rs:518) -> RpPairingFile saved. Pairing a new host over Wi-Fi (_remotepairing._tcp pair-setup) is refused by the device (early eof after pair-verify fails): USB is required the first time. 2) Over Wi-Fi with the cable unplugged: TCP to 192.168.1.18:49152, RpPairingSocket, RemotePairingClient.connect (pair-verify), create_tcp_listener -> port, TCP to that port, connect_tls_psk_tunnel_native(encryption_key), jktcp Adapter, RSD handshake: 85 services.
