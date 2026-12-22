---
id: TASK-00fec66fd799
type: task
slug: compote-info-battery-storage-and-identity-of-the
title: "compote info: battery, storage and identity of the device"
created: 2026-12-22T11:35:55Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  compote info prints the device's name, model, iOS version, battery level and charging state, storage used and free, and Wi-Fi address, with --json for scripts, over USB and Wi-Fi; a value the device does not give is left out, not an error; unit tests cover both outputs; docs/commands.md describes it; checked once on a real iPhone, recorded in the task log.
criteria_by: creator
proof:
  - type: commit
    ref: 4052ce003e96fb328c2823523357c2e30228137f
    criteria: f24162b39246
    via: submitted
schema: 4
version: 5
---

compote-device info already prints part of it from lockdown; battery is com.apple.mobile.battery, storage com.apple.disk_usage. Lot 1 of what Sean asked on 2026-12-22.
