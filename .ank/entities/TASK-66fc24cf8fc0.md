---
id: TASK-66fc24cf8fc0
type: task
slug: compote-airdrop-send-and-receive-on-linux-tried
title: compote airdrop send and receive on Linux, tried with a real iPhone
created: 2026-12-22T15:06:09Z
author: worker-c9c0-airdrop
status: open
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - docs/**
blocked_by: [TASK-6e92f656e441, TASK-f0aec8d9f462, TASK-cd6f131aaa48]
done_criteria: |
  On a real Linux computer and an iPhone on Everyone for 10 minutes, compote airdrop send and receive each move a photo and a file of at least 20 MB, with the same SHA-256 where the original can be read; the task log records the card, kernel, iOS version, channel, speeds, 20 starts of the radio in a row with the number of failures or panics, and the state of the Wi-Fi after each; docs/commands.md documents the command, what the iPhone must allow and that Wi-Fi is down meanwhile on the cards where it is.
criteria_by: creator
schema: 4
version: 1
---

Not to be claimed before Sean accepts ADR-26538353b36b. Sources: the log of TASK-c9c090bf73db. owly (MIT) is the one to read; copy nothing from OWL, OpenDrop, nekodrop or itlwm (GPL). The iPhone and the Linux computer are Sean's: the runs are the orchestrator's. A panic loses unsaved work, so the computer is chosen by Sean.
