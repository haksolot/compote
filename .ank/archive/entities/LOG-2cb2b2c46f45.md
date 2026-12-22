---
id: LOG-2cb2b2c46f45
type: log
title: "6/6 The rest of AirDrop, what the receiver must allow, and what compote already has. Main source:"
created: 2026-12-22T15:05:36Z
author: worker-c9c0-airdrop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 13
schema: 4
version: 1
---

 owly's docs/SPEC.md (MIT), cross-read with the CISPA paper; its open questions are in docs/open-questions.md.
Receiver: the iPhone on "Everyone for 10 minutes", Wi-Fi and Bluetooth on, awake; it goes back to Contacts Only by itself. In that mode it answers /Discover from anyone, no Apple certificate asked, and still prompts at /Ask. Contacts Only needs a certificate and a signed record that Apple issues to an Apple ID: out of scope. AirDrop codes (iOS 26.2, https://9to5mac.com/2025/12/12/ios-26-2-adds-new-airdrop-codes-feature-heres-how-it-works/) admit a non-contact for 30 days; no open implementation found. When the computer receives, I read nothing in the protocol that needs a mode on the iPhone, but owly's README advises Everyone; to be tried.
Steps: BLE advertisement, company 0x004C, type 0x05, 18 bytes, zero hashes are enough for Everyone; AWDL sync and election; mDNS _airdrop._tcp over IPv6 link-local; TLS 1.2 or 1.3 with a self-signed certificate, no name check; POST /Discover, then on a second connection /Ask (binary plist, held until the user answers) and /Upload (gzip or DVZip of an odc cpio).
Traps recorded there: an unknown path crashes sharingd on the phone, so never send one; /Upload must use /Ask's connection; the iPhone's mDNS may not arrive, so try /Discover on port 8770 of each AWDL peer. iOS 18.7 and macOS 15 never listed the PC in nekodrop issue 51. nekodrop warns that iPhones with Apple's own modem are unreliable.
Crates in the workspace (Cargo.toml and Cargo.lock read): tokio, rustls with aws-lc-rs and tokio-rustls (TLS both sides), rcgen 0.14 (self-signed certificate, now only through isideload), plist (binary plists), flate2 (gzip and zlib for DVZip), httparse and hyper in the lock (HTTP). mdns-sd 0.23 works on the system's interfaces, so it fits only if AWDL is one (a TUN on Linux, needs CAP_NET_ADMIN; Wintun on Windows, whose DLL licence allows shipping it beside a program using its API). A userspace TCP would need no interface, firewall rule or Wintun, but mDNS would then be ours to write; jktcp, idevice's, is in the lock and does IPv6, but its API only connects to one peer and has no listen, so it could send and not receive. libc and windows-sys are there; nl80211 has no crate in the workspace.
To write: the odc cpio, DVZip, the AWDL frames and state machine, nl80211, BLE advertising (BlueZ over D-Bus on Linux; on Windows WinRT's BluetoothLEAdvertisementPublisher accepts manufacturer data). compote's Bluetooth code today only captures.
Licences: MIT: owly, winawdl outside radio/ and awdl/. GPL: OWL, OpenDrop, airdrop-linux (3.0), nekodrop, itlwm, devourer (2.0). J1mmyLau/ax201-offline-149-awdl: licence not recognised by GitHub. No code was copied from any.
