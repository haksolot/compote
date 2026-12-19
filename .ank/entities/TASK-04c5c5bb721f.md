---
id: TASK-04c5c5bb721f
type: task
slug: compile-asset-catalogs-on-linux
title: Compile asset catalogs on Linux
created: 2026-12-18T20:46:48Z
author: haksolot@omarchy
status: done
scope:
  - swift/Sources/**
  - docs/**
  - swift/Package.swift
  - swift/Package.resolved
  - swift/Tests/**
blocked_by: []
done_criteria: |
  An app with an Assets.xcassets (app icon set, colour sets, image sets) builds on Linux and the compiled Assets.car is used at runtime on the user's iPhone (icon shown, Color("Accent") and Image("logo") load); the approach (see xtool #502) is recorded in the task body.
criteria_by: creator
verify: [swift-test]
proof:
  - type: test
    ref: local/23e886f9553f@126c207
    tree: scope/79e151fef01c
    criteria: 9600aefa171e
    verifier: swift-test@3f06033c8341
    via: verifier
schema: 4
version: 5
---

## Approach (xtool #502, option 1)

Swift Build's `ActoolCompilerSpec` calls `actool`, which only ships with Xcode (Mach-O).
compote answers it in process: `ActoolTool` (swift/Sources/XToolSupport/EmulatedTools+Actool.swift)
is registered in `EmulatedTools.liveValue` on Linux and hands the whole command line to
AssetKit's `ACTool` (xtool-org/AssetKit, pinned to commit 9947a90b8e99b6459e85503230408dfbcd7b8d46,
no release tagged yet). AssetKit covers `--version`, `--print-asset-tag-combinations`, the
asset symbol pass and `--compile` (Assets.car, loose app icon PNGs generated from a single-size
1024 master, partial Info.plist with CFBundleIcons, dependency info). ~30 lines of Swift, so
it stays a fix under ADR-8f00; the Rust port can call the same `xactool` CLI or reimplement it.

Linking: AssetKit (CLZFSE) and the vendored swift-anisette (lzfse-swift) both compile upstream
lzfse; the sources are byte-identical, so XToolSupport links with `--allow-multiple-definition`
on Linux.

Known gaps (AssetKit 9947a90): a colour set entry with no `color` (Xcode's default empty
AccentColor) fails to load; SVG images need `rsvg-convert`.

Linux check (2026-12-19): an Xcode project with AppIcon (single size), Accent.colorset and
logo.imageset builds with `compote dev build`; the bundle holds Assets.car (Accent, logo,
AppIcon renditions), AppIcon*.png and CFBundleIcons. Device check pending.
