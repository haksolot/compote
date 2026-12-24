---
id: LOG-678fa54af42f
type: log
title: Swift -> Rust subcommand table (swift/Sources/XToolSupport vs rust/crates/compote/src/main.rs, base
created: 2026-12-21T20:51:15Z
author: worker-e8dd
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 2
schema: 4
version: 1
---

 ceba5e5). SAME: setup (Rust adds --accept-msvc-license); doctor [--no-devices --device-timeout]; auth status; sdk status; sdk remove; new [name -t --bundle-id --org-id --no-git --skip-setup]; devices [--usb/--network/--all --wait/--no-wait]; launch [conn app --console -- args]; logs [conn app --all-processes --match --env --frameworks]; crashes [conn app --env --limit --out]. PARTIAL: auth login lacks -p/--password and -m/--mode; auth logout lacks -r/--reset-2fa; sdk install takes only Xcode.xip (Swift also Xcode.app and darwin.xtoolsdk) and has no --slim (always slim); dev run lacks --scheme (Xcode projects) and -s/--simulator (macOS), and its --watch is the device rebuild loop where Swift's was simulator hot reload; dev build lacks --scheme, -s/--sign and -i/--ipa; new writes no buildServer.json. MISSING: sdk build <path> <out> [--arch]; sdk update; metal-toolchain install/uninstall/status; dev generate-xcode-project; dev build-server [--triple --scheme]; ds anisette; ds teams/certificates/devices/identifiers/profiles list; install [conn path], uninstall [-u bundleID], wifi enable [-u] and wifi status (these four implemented in this task). NOT PORTED: _emulate (hidden; swift-build's emulated actool/codesign/derq/swiftc), which the Rust build, driving swiftc itself, does not need. Rust only: dev sign.
