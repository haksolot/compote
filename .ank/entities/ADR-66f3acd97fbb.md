---
id: ADR-66f3acd97fbb
type: adr
slug: on-windows-compote-fetches-the-msvc-runtime-and
title: On Windows, compote fetches the MSVC runtime and Windows SDK pieces from Microsoft only for a user who confirms a Visual Studio licence
created: 2026-12-21T19:27:02Z
author: worker-5f31
status: accepted
scope:
  - rust/crates/compote/src/toolchain/**
constraint: |
  On Windows, compote downloads the MSVC C runtime and Windows SDK files that host builds need only from Microsoft's servers, pinned by SHA-256, and only after the user confirms they hold a Visual Studio licence and accepts Microsoft's licence terms; compote never ships or hosts them.
ratified: a03fdf877b4f
anchor: ad132143ecef7a15e7a32b46a27504bf92457021
verified:
  - by: seanl@sean-laptop
    at: 2026-12-21T20:05:59Z
schema: 4
version: 2
---

## Context

TASK-5f31 asks that compiling Package.swift on Windows no longer needs Visual Studio Build
Tools installed by hand. Measured with Swift 6.4.4 (task log): SwiftPM compiles the manifest
for the host and links it with lld-link from the toolchain, so link.exe is not needed; what
it needs is headers and import libraries, found through two variables, INCLUDE and LIB:

- the Windows SDK: ucrt, um and shared headers, ucrt/x64 and um/x64 import libraries;
- the MSVC C runtime: vcruntime headers (included by the UCRT headers) and msvcrt.lib,
  vcruntime.lib, oldnames.lib.

Both are Microsoft's, not redistributable by compote, and published on Microsoft's servers
with a SHA-256 for every file in the Visual Studio manifest (VisualStudio.vsman, channel
17.14): packages Microsoft.VC.14.44.17.14.CRT.Headers.base and .CRT.x64.Desktop.base
(VSIX, 2 MB and 52 MB) and the Win11SDK_10.0.26100 MSIs with their cabinets.

Their licences differ:
- Windows SDK (sdk_license.rtf, 10.0.26100): "You may install and use any number of copies
  of the software on your devices to design, develop and test your programs that run on a
  Microsoft operating system." The manifest compiled on the user's machine is such a program.
- MSVC C runtime (Microsoft Visual Studio 2022 Build Tools licence, LinkId=2179911): "Use of
  the software requires a valid license to one of the Visual Studio Products", except to
  build Open Source Dependencies. Visual Studio Community is such a licence, free for
  individuals, open-source work and small organisations; enterprises need a paid one.

So the C runtime can be had legally only by a user who holds a Visual Studio licence. No
open-source replacement fits: Swift's Windows SDK module maps name the MSVC headers, and
swapping mingw-w64's in would be a workaround, not a supported configuration.

## Decision

compote fetches the Windows SDK and MSVC C runtime pieces a host build needs from
Microsoft's own servers, each pinned by the SHA-256 Microsoft publishes for it, unpacked
into compote's cache and passed to Swift through INCLUDE and LIB. Before the first
download compote shows the Build Tools licence and the Windows SDK licence and asks the
user to confirm that they hold a Visual Studio licence (Community included) and accept
the terms; without that confirmation compote downloads nothing and names Visual Studio
Build Tools as what to install. compote never hosts or ships these files.

## Alternatives

- Keep Visual Studio Build Tools as a prerequisite the user installs (an explicit exception
  to ADR-4d50). Simpler; the user meets the same licence in Microsoft's installer.
- Fetch the Windows SDK only, and require Build Tools for the C runtime: still an install.
- Open-source C runtime (mingw-w64): rejected, unsupported by Swift on Windows.

## Consequences

- A Windows user without a Visual Studio licence still installs Build Tools (or cannot
  build): compote says so instead of downloading.
- Bumping the pinned MSVC or SDK version is a one-line change with new hashes from the
  manifest.
