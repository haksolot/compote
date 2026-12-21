---
id: LOG-da7aabd0b3a1
type: log
title: Reproduced without a device (rust/crates/compote-device/tests/afc_repro.rs, cargo test -p
created: 2026-12-21T23:38:14Z
author: worker-273d
scope:
  - rust/crates/compote-device/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-273dd36cf43e
seq: 1
schema: 4
version: 1
---

 compote-device --test afc_repro, debug, 1 run): idevice 0.1.68's own upload sequence (afc.open WrOnly, fd.write_entire, fd.close, as utils/installation/helpers.rs afc_upload_file does it) against a fake AFC peer on tokio::io::duplex. Peer hangs up after the Write request: panic at idevice-0.1.68/src/services/afc/inner_file.rs:483 'AFC file descriptor for "PublicStaging/x.ipa" dropped without calling .close().await'. Peer answers Write with AFC status 1 then FileClose with status 0: no panic, Err(Afc(UnknownError)) returned. Peer answers Write OK then FileClose with status 1: same panic. So the panic needs FileClose to fail, and a failed write alone does not cause it. Cause in idevice: InnerFileDescriptor::close_inner (inner_file.rs:317) does send_packet(FileClose).await? and sets dropped=true only after it succeeds; on any close error the Pin<Box> drops inside close() with dropped=false and Drop runs debug_assert!(false) (in release it println!s to stdout instead, then the write error is returned). OwnedInnerFileDescriptor::close_inner (line 361) has the same shape. On the iPhone, locked over Wi-Fi, the RSD connection presumably died mid-upload, so write and close both failed: not measured on the device.
