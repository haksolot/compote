---
id: ADR-4d50c8a3fb83
type: adr
slug: compote-needs-nothing-installed-beside-it
title: compote needs nothing installed beside it
created: 2026-12-21T10:23:30Z
author: seanl@sean-laptop
status: accepted
scope:
  - rust/**
  - swift/Sources/**
  - scripts/**
  - .github/workflows/**
  - docs/**
constraint: |
  compote requires no program or service installed beside it, except Apple's services, files whose licence forbids redistribution (fetched from their owner for the user), and what the operating system owns; everything else is carried in compote's binaries or downloaded by compote itself as pinned, checked files.
ratified: c01f8c439915
anchor: 58814285d8264dad4a9867eabf9e5f2e431e6b14
verified:
  - by: seanl@sean-laptop
    at: 2026-12-21T10:53:25Z
schema: 4
version: 2
---

## Context

compote's promise is to make building, signing and installing iOS apps simple on every
platform. On 2026-12-20 the Windows port worked end to end, but only after installing by
hand: Apple Devices (for usbmuxd), Swift for Windows, Visual Studio Build Tools, and
downloading Xcode.xip; on Linux usbmuxd, Swift, librsvg and FFmpeg are system packages.
Each one is a step a user can get wrong, differs per platform, and is outside compote's
control (versions, availability, behaviour).

## Decision

A user installs compote and nothing else. What compote needs, it either carries in its own
binaries (usbmux over USB, pairing records, image decoding, SVG rendering) or downloads
itself, on first use or through `compote setup`, as pinned and checked files (ADR-3c99),
preferably built and published by compote's own CI from pinned sources (as `ld64.lld`).

Exceptions, kept explicit:
- Apple's services (login, developer API, signing server, downloads): compote cannot
  replace them.
- Files whose licence forbids redistribution, first of all the iOS SDK from Xcode.xip:
  compote fetches them from their owner on the user's behalf, never from a copy it hosts.
- What the operating system provides and owns (usbmuxd on macOS, kernel USB drivers):
  compote uses it rather than fighting it. A one-time permission step (a udev rule on
  Linux, a WinUSB binding on Windows) is acceptable when compote performs it itself.

## Consequences

- Every external program or service compote uses today gets a task to embed it or fetch it
  pinned, and `compote doctor` reports what is still missing.
- compote's release pipeline grows: it builds and publishes toolchain pieces (`ld64.lld`,
  OpenAppleMacrosServer, possibly a slim Swift toolchain) for each supported host.
- Bumping a pinned piece is a deliberate one-line change with a new hash.
