---
id: ADR-08be1afd985a
type: adr
slug: the-companion-app-lives-in-companion-and-compote
title: The companion app lives in companion/ and compote carries it unsigned
created: 2026-12-22T12:31:29Z
author: worker-240b-companion
status: superseded
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
constraint: |
  The companion iOS app's source lives in companion/; compote's binary carries it unsigned, built with compote on a maintainer's machine and committed with the hash of the sources it was built from, which CI checks; compote signs and installs it with the user's Apple ID; the app listens only on the device's loopback, only when compote launched it with a one-time token that both sides prove, and captures only while a connected compote asks, showing it on screen; it keeps the microphone in the background or locked only when the user asked for that with an option.
ratified: 331c5ee700f0
anchor: d25550c2ff2307d2837d04b9d5cd6adf0ff2d61c
verified:
  - by: seanl@sean-laptop
    at: 2026-12-22T14:54:10Z
schema: 4
version: 9
---

## Context

iOS gives a computer no access to the camera, the microphone or the speaker: an app on the
device has to, with its user's permission. TASK-240b built a prototype
(`rust/crates/compote-device/examples/companion` and `compote companion`): the app listens on
the device's loopback, compote reaches it with usbmux.

ADR-4d50 lets compote require nothing installed beside it. An app on the *device* is not beside
compote, but the user should not have to find or build it either: compote has to bring it. An iOS
app is signed for its user: compote can't publish one that runs everywhere, only an unsigned
one that it signs with the user's Apple ID, as it does for any app.

Ways to bring it:

1. Carry the unsigned app in compote's binary. The app and the protocol always match, nothing is
   downloaded. compote grows by the size of the app: the debug build is 550 KB, uncompressed and unsigned.
2. Publish it with each release, pinned by hash (ADR-3c99), and download it on first use. Same
   build work, plus a download that can fail and a hash to update at each change.
3. Carry the source and build it on the user's machine. It needs the Swift toolchain and
   Xcode.xip, several GB, for someone who may only want a microphone.

## Decision

- The source lives in `companion/` at the root of the repository, a Swift package with its
  compote.yml: it is neither a Rust crate nor part of the Swift implementation (ADR-8f00).
- compote's binary carries it (way 1), unsigned and in release. It is built with compote on a
  maintainer's machine and committed with the hash of the sources it was built from. CI builds
  no iOS app: it compares that hash with the sources, and fails when they changed without a new
  build.
- `compote companion` installs it when it is missing or of another version, after saying so:
  signed with the user's Apple ID, through the same path as `compote install`.
- compote-device holds the protocol and the connection, and decodes nothing (ADR-58e9). What
  shows or records frames is another crate's business.
- The app listens on 127.0.0.1 only, and only when compote launched it, with a token made for
  that launch and passed as a launch argument. Both sides prove that they hold it (HMAC-SHA256
  over two nonces) before anything else is said. The token is needed because any app of the
  device can connect to another's loopback port, and would otherwise get the camera through the
  companion's permission; it is mutual because another app could listen on the port first.
- Capture starts when a connected compote asks, ends with the connection or after 5 s of
  silence, and is shown on the app's screen.
- The app declares the `audio` background mode, but goes on listening to the microphone in the
  background or behind the lock screen only when that was asked for with an option of
  `compote companion`. Without it, the app itself stops the microphone when it leaves the screen.

## Consequences

- With a free Apple ID the app takes one of the 3 places for sideloaded apps and has to be
  signed again every 7 days.
- Its App ID counts in the 10 a free account may register in 7 days. It happened during the
  prototype's test: none was left, and the app had to be installed under the App ID of another
  one. compote has to say so when it can't install the app, and `compote companion --app` lets
  the user name the app that carries it.
- The launch needs the developer disk image and Developer Mode, as `compote dev` does.
- USB only: the port is on loopback, which the Wi-Fi tunnel does not reach.
- The repository holds a built app, and grows by its size at each new build. A reviewer can't
  read it: CI proves that the sources didn't change since, not that the app comes from them.
- NFC (TASK-9ff3) would need an entitlement in the same app, and other permissions.

## Open points

Answered by the first runs on an iPhone (iOS 27.3, USB, 2026-12-22): the connection arrives from
127.0.0.1 and the port is refused from the network; median delay 46 ms for the camera, 9 ms for
the microphone, about 163 ms to the loudspeaker, 60 of them being what compote sends ahead.
In the background (1 run each): with nothing declared, camera and microphone stop at once and iOS
closes the connection; with the `audio` mode, the microphone has no gap for 20 s on the home
screen and 19 s locked, and the camera stops and comes back with the app. No option can keep the
camera: iOS gives it to the app on screen only.

- OPEN: the same through the other way to USB: compote's own usbmux and Apple's service were not
  told apart in those runs.
- OPEN: whether the app is a part of every compote binary, or only of those that ask for it
  (a cargo feature), if its release build is larger than expected.

Decided by Sean on 2026-12-22: built on a maintainer's machine rather than by CI. A macOS runner
is paid by the minute and was twice not available that day; a Linux one would need Xcode.xip,
which its licence keeps us from hosting.
