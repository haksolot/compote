---
id: ADR-8dec056e60af
type: adr
slug: an-app-is-fetched-from-the-device-from-the-signe
title: compote fetch has the installed app copy itself through the debugger; kept files are an option
created: 2026-12-22T13:07:15Z
author: worker-3963-fetch
status: accepted
scope:
  - rust/crates/compote-device/src/container.rs
  - rust/crates/compote/src/device/fetch.rs
  - rust/crates/compote-device/src/bundle.rs
constraint: |
  compote fetch copies the installed .app with nothing prepared: it restarts the app, has it copy its own bundle to its tmp through the debugger, closes it, fetches the copy and removes it from the device. The .ipa and debug symbols are left on the device only when compote install --keep-ipa asks for it, in Library/compote of the app's data container, with a manifest written last that holds each file's size and SHA-256 and the installed bundle's path; compote fetch --kept copies them, checking the hashes and warning when the bundle's path changed, and --remove-kept removes them. No local file is ever replaced, and only apps signed for development are handled.
ratified: 87363b6943ac
anchor: 2c2d4bea28552c551b3b14bc3c5af37892a0b47f
verified:
  - by: seanl@sean-laptop
    at: 2026-12-23T02:02:21Z
schema: 4
version: 4
---

Decided by Sean on 2026-12-22, after the orchestrator's tries on an iPhone (iPhone16,1, iOS 27.3; TASK-39635a28d3c8, LOG-14c3f90663dc). It replaces the first proposal, where the kept .ipa was the normal way.

Why the debugger is the normal way: it needs nothing before the need arises, costs no space on the device once done, and gives the installed files themselves. In those tries it gave the same files as the .ipa kept at install. Its price: the app is restarted then closed, the device must be unlocked with Developer Mode on, and it rests on debugserver packets and on the layout of the libraries in memory, which an iOS update can change.

Why --keep-ipa stays: a .dSYM is never installed, so only this carries the symbols to another computer. fetch says when kept files exist.

Library/compote stays the place. iOS empties Library/Caches when space is short; the price is that a backup is expected to include the files, and AFC offers no way to exclude them.

compote dev doesn't take --keep-ipa for now.

An install without --keep-ipa leaves files kept before: seen in the tries, the bundle's path had changed and fetch warned.

Not tried yet when this was written: an app with frameworks or extensions, a large app, a release build, a backup of the device, --symbols with a .dSYM.
