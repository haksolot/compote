---
id: TASK-b1df10d6c55c
type: task
slug: windows-radio-first-half-take-the-wi-fi-card-and
title: "Windows radio, first half: take the Wi-Fi card and give it back"
created: 2026-12-22T15:06:09Z
author: worker-c9c0-airdrop
status: open
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - docs/**
blocked_by: [TASK-66fc24cf8fc0]
done_criteria: |
  On a Windows computer that Sean named for it, a UMDF driver of compote's own takes the Intel card, reads its identity and gives it back to Intel's driver, with no firmware loaded and no DMA; Windows' Wi-Fi works again after 50 cycles, after the process is killed, after the driver's host is killed with an iPhone plugged in, after sleep and after a restart; uninstalling leaves no driver package, certificate or service; the task log records each count and any case that needed a restart or a power cut, and states whether Intel's firmware licence lets compote go further on Windows, with who said so.
criteria_by: creator
schema: 4
version: 1
---

Not to be claimed before Sean accepts ADR-26538353b36b. Sources: the log of TASK-c9c090bf73db. owly (MIT) is the one to read; copy nothing from OWL, OpenDrop, nekodrop or itlwm (GPL). The gate of the Windows part: one unrecovered card here ends it. Never on Sean's working computer without his word. MIT source to read: winawdl's driver/regproxy.
