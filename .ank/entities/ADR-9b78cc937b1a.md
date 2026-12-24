---
id: ADR-9b78cc937b1a
type: adr
slug: a-watch-app-is-installed-through-the-paired-ipho
title: A watch app is installed through the paired iPhone, by the iPhone's transfer or straight into the watch's developer services
created: 2026-12-24T08:45:19Z
author: worker-6f12
status: accepted
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
constraint: |
  compote builds a watchOS app as a single-target app embedded in Watch/ of an iOS app (a minimal stub container when watch-only), and installs it through the paired iPhone, either by the iPhone's own transfer or, for free accounts, by the companion proxy to the watch's own lockdown and streaming_zip_conduit with a trust record of the watch's own; compote never turns Developer Mode on by itself; watchOS support is written in Rust, never in the Swift implementation.
supersedes: ADR-bcee237fd99e
ratified: 8973f453cb72
anchor: b915ee4aa5819302e508cdfa1e0e7434a2b918c0
verified:
  - by: seanl@sean-laptop
    at: 2026-12-24T08:47:56Z
schema: 4
version: 2
---

## Context

ADR-bcee has the iPhone transfer the watch app, as the App Store does. TASK-2cfa measured that watchOS 10.6.2 refuses a free account's app that way (MIInstallerErrorDomain 111, "not allowed to be installed from this source"). Research in TASK-9edf (its log has the links) found that the refusal is tied to that route: several projects install free-account watch apps through the iPhone's companion proxy, which forwards the watch's own lockdownd, then the watch's `streaming_zip_conduit`. It has been done from Windows and Linux on watchOS 26 and 27, and from a Mac on 10.6.2. Nobody was found to have paired a watch on 10.6.2 without a Mac: the trial in TASK-9edf decides that. Accept this ADR to allow the trial; it is worth nothing if the trial fails.

## Decision

- The shape of the app and the language stay those of ADR-bcee.
- The install has a developer route: companion proxy, lockdown pairing with the watch, streaming_zip_conduit. It still needs the paired iPhone, by USB or by the tunnel compote already opens. No network connection to the watch itself, no Bluetooth.
- The iPhone's own transfer stays for paid accounts.
- compote only reveals the Developer Mode switch. The person turns it on, restarts the watch and confirms.
- With several paired watches, compote refuses until one can be told from the other.

## Consequences

- The watch's trust record is a private key: stored like the other credentials, never logged.
- streaming_zip_conduit is missing from idevice: compote writes its own (ADR-c1db), from MIT sources only (go-ios, isideload, Apparition).
- A watch-only app may no longer need the stub container on this route; to be measured before SPEC-246b changes.
- The app is opened by hand: no remote launch or debugging is promised.

## Rejected

RemotePairing over the watch's Wi-Fi, as Xcode does: it needs a Bluetooth control channel nobody has published, and is fragile even with Xcode.
