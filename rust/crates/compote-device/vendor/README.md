# Vendored crates

## idevice 0.1.68, patched

`idevice/` is the crates.io package `idevice` 0.1.68 (MIT, https://github.com/jkcoxson/idevice),
extracted from `idevice-0.1.68.crate`, whose SHA-256 is
`f5d7799c8497cef60ddfd38f7d92e267b9fa5d0b18e7691d31041453007400ca` (the checksum the
lockfile carried before the patch), with `idevice.patch` applied. `rust/Cargo.toml` puts it in
place of the registry crate with `[patch.crates-io]` and keeps it out of the workspace.

The patch (TASK-273d):

- `src/services/afc/inner_file.rs`: `close_inner` marks the file descriptor closed before it
  sends `FileClose`, for borrowed and owned descriptors. Upstream marks it after the close
  succeeds, so a `FileClose` that fails (a connection that died during the upload: the iPhone
  locked over Wi-Fi on 2026-12-21) dropped the descriptor unmarked, and its `Drop` ran
  `debug_assert!(false, "AFC file descriptor ... dropped without calling .close().await")`:
  a panic in debug builds that hid the upload's error, a line on stdout in release builds.
- `src/utils/installation/mod.rs`: `InstallPackage` and the `prepare_*_upload` functions are
  public, so that compote-device uploads and installs in two steps and reports a failed
  upload as an AFC error (`compote_device::install`). `helpers.rs` derives `Debug` for
  `InstallPackage` now that it is public.
- `src/usbmuxd/mod.rs` (TASK-4ad9): the TCP connection to usbmuxd (Apple's service on
  Windows) sends small packets at once, instead of holding a touch until the packet before
  it is acknowledged.
- `src/services/core_device/display_stream/negotiation.rs` (TASK-4ad9):
  `build_screen_video_offer_with` offers another feature list and highest bit rate, for
  `mirror-stream --try`.
- `Cargo.toml`: `deprecated` is allowed, since a path dependency's warnings are not capped as
  a registry crate's are, and upstream calls deprecated rustls builders.

To move to a newer idevice: if it fixes the close (the descriptor is marked closed whatever
`FileClose` returns) and exports the upload helpers, drop this directory and the
`[patch.crates-io]` entry; otherwise extract the new `.crate`, check its SHA-256 against
crates.io, and apply `idevice.patch` again. `cargo test -p compote-device install::` goes red
without the close fix.
