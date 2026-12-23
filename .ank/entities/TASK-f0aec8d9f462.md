---
id: TASK-f0aec8d9f462
type: task
slug: the-bluetooth-advertisement-that-wakes-airdrop-f
title: The Bluetooth advertisement that wakes AirDrop, from Linux and Windows
created: 2026-12-22T15:06:08Z
author: worker-c9c0-airdrop
status: done
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
blocked_by: []
done_criteria: |
  compote sends AirDrop's BLE advertisement (company 0x004C, type 0x05, no contact hash) through BlueZ on Linux and WinRT on Windows, without root or administrator and with no driver changed, and stops it when the process ends or is killed; a test checks the bytes; the task log records, for each system, a second device that received them, and says what is needed when Bluetooth is off or absent.
criteria_by: creator
proof:
  - type: commit
    ref: baf02bb
    criteria: 41297f286184
    via: submitted
schema: 4
version: 5
---

Not to be claimed before Sean accepts ADR-26538353b36b. Sources: the log of TASK-c9c090bf73db. owly (MIT) is the one to read; copy nothing from OWL, OpenDrop, nekodrop or itlwm (GPL). It touches neither the Wi-Fi card nor its driver. Checks with the iPhone are the orchestrator's.
