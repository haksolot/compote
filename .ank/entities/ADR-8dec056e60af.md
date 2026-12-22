---
id: ADR-8dec056e60af
type: adr
slug: an-app-is-fetched-from-the-device-from-the-signe
title: An app is fetched from the device from the signed .ipa compote install --keep-ipa left in its data container
created: 2026-12-22T13:07:15Z
author: worker-3963-fetch
status: proposed
scope:
  - rust/crates/compote-device/src/container.rs
  - rust/crates/compote/src/device/fetch.rs
constraint: |
  compote leaves a copy of an installed app on the device only when --keep-ipa asks for it, in Library/compote of the app's data container, with a manifest written last that holds each file's size and SHA-256 and the installed bundle's path; compote fetch checks those hashes, warns when the bundle's path changed, replaces no local file, and only ever handles apps signed for development.
schema: 4
version: 1
---

Proposed before any try on an iPhone (TASK-3963): the open points below decide whether it stands.

Two ways were prepared.

1. Keep the .ipa at install (this proposal). Also carries the debug symbols, which are never installed. It costs the size of the .ipa and symbols on the device, and must be asked for before the need arises.
2. Copy the installed bundle with nothing prepared: launch the app, attach through debugproxy, have it call copyfile(3) from its bundle to tmp in its container, stop it, fetch the copy, remove it. It gives the installed files themselves, but restarts the app, needs an unlocked device and the developer disk image, and rests on the shared cache's layout and debugserver packets. An example today (examples/app_copy.rs), a fallback command if it works.

Open points, for the tries on the iPhone:
- Does house_arrest open the container of an app just installed and never launched?
- Does the bundle's path change at each install, an upgrade by compote dev included? The warning of fetch depends on it.
- Does Library/compote survive an update? Is it in a backup, and at what size? Library/Caches would leave backups alone, but iOS may empty it when space is short. AFC offers no way to mark a file as excluded from backups.
- Does way 2 work at all? If it does, is the default way to fetch the copy of the bundle, with the kept .ipa only for symbols?
- compote dev installs without --keep-ipa: should it take the option too, and should an install without it remove an .ipa kept before?
