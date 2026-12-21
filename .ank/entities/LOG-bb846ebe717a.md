---
id: LOG-bb846ebe717a
type: log
title: "Windows toolchain pin: swift-6.4.4-RELEASE-windows10.exe (2,100,743,696 bytes) is a WiX Burn"
created: 2026-12-21T19:32:14Z
author: worker-5f31
scope:
  - rust/crates/compote/**
  - scripts/**
  - .github/workflows/**
  - docs/**
about: TASK-5f31b2fbf081
seq: 3
schema: 4
version: 1
---

 bundle: Authenticode signature Valid (signer CN=Apple Inc., DigiCert Trusted G4 Code Signing CA1), checked with Get-AuthenticodeSignature. Its manifest names 3 attached LZX cabinets after the engine (offset 0x140818): AssertsToolchainContainer 841,137,442 B, NoAssertsToolchainContainer 684,858,094 B, SharedContainer 573,424,748 B. compote takes the last two by HTTP Range (download.swift.org answers 206) = 1.26 GB instead of 2.1 GB. SHA-256 computed from the signed file: NoAsserts babc9dfd...5947, Shared 824116af...eaa4; their SHA-512 equal the Hash the signed manifest gives (9D63.. / CBEB.. / 5BEF..). swift.org publishes no .sig and no checksum for the Windows installer (swift_releases.yml has checksums only for the static, wasm and android SDKs). Payloads used: bld/cli.noasserts.{msi,cab}, rtl.amd64.{msi,cab}, windows.msi + windows.cab + sdk.windows.x64.cab; unpacked as INSTALLROOT, with the MSI's type-35 custom actions (RUNTIMEDIR_amd64 -> Runtimes/6.4.4/usr/bin) followed.
