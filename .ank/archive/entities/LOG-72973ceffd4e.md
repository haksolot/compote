---
id: LOG-72973ceffd4e
type: log
title: Fixed in a vendored idevice, not a fork (no remote to host, Sean's go not needed) and not
created: 2026-12-21T23:48:40Z
author: worker-273d
scope:
  - rust/crates/compote-device/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-273dd36cf43e
seq: 2
schema: 4
version: 1
---

 compote-device alone: the panic is inside idevice's FileDescriptor::close, which compote-device cannot reach. 0c8b5d2 vendors idevice 0.1.68 unchanged under rust/crates/compote-device/vendor/idevice (.crate SHA-256 f5d7799c...00ca, equal to the lockfile checksum; in the task scope); 49e88d2 patches it (close_inner marks the fd closed before FileClose, borrowed and owned; installation helpers prepare_*_upload and InstallPackage made public; Debug on InstallPackage; deprecated allowed since a path dependency's warnings are not capped), wires it with [patch.crates-io] + workspace exclude in rust/Cargo.toml, and adds compote_device::install (upload over AFC with context 'uploading the app to the device over AFC', then installation_proxy; dir -> upgrade, file -> install, as idevice did), used by Link::install and the helper's USB and RSD install. Regression tests install::tests (install_rsd against a fake RSD check-in + AFC peer, one-file .app): debug 1 run green, 2 passed; with the two 'dropped = true' lines commented out, 1 run, both FAILED, panicked at vendor/idevice/src/services/afc/inner_file.rs:491 'AFC file descriptor for "PublicStaging/Hello.app/Hello" dropped without calling .close().await'; restored, green. Release (cargo test --release -p compote-device --lib install::), 1 run: 2 passed. Errors printed: 'uploading the app to the device over AFC: device socket io failed: early eof' (hang-up on write) and 'uploading the app to the device over AFC: afc error: Unknown error: Unknown error' (FileClose status 1). cargo clippy --all-targets (workspace): only the known compote-anisette profile.rs:352 warning; cargo fmt --check clean; cargo test -p compote-device: 103+2 passed, 1 ignored. Not verified: on the iPhone (Sean plugs it tomorrow; UDID 00008130-0010393A366A001C), so the device-side cause (connection dying while locked over Wi-Fi) is inferred, not measured; whole-workspace cargo test not run. Upstream report text, if Sean wants one (not filed): 'afc: InnerFileDescriptor::close_inner and OwnedInnerFileDescriptor::close_inner set dropped = true only after FileClose succeeds; when FileClose fails (e.g. the connection dropped mid-write), close() returns Err and the boxed descriptor is dropped with dropped == false, so Drop hits debug_assert!(false, "AFC file descriptor ... dropped without calling .close().await") and panics in debug builds (prints to stdout in release). utils::installation::afc_upload_file calls close after a failed write, so any upload over a dying connection panics. Suggested fix: mark the descriptor dropped before sending FileClose.'
