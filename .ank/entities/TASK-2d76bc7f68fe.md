---
id: TASK-2d76bc7f68fe
type: task
slug: windows-radio-second-half-airdrop-both-ways-with
title: "Windows radio, second half: AirDrop both ways with the Intel card"
created: 2026-12-22T15:06:10Z
author: worker-c9c0-airdrop
status: open
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - docs/**
blocked_by: [TASK-b1df10d6c55c]
done_criteria: |
  On the same computer, compote loads Intel's firmware (pinned, SHA-256 in the source, listed in docs/how-it-works.md), hears and sends AWDL frames, and moves a photo and a 20 MB file each way with an iPhone; the card's DMA is shown stopped after the process and the driver's host are each killed during a transfer, 20 times each, with an iPhone plugged in; Wi-Fi is back after each; the task log records speeds and failures, and the docs say what is installed, its risk and how to remove it.
criteria_by: creator
schema: 4
version: 1
---

Not to be claimed before Sean accepts ADR-26538353b36b. Sources: the log of TASK-c9c090bf73db. owly (MIT) is the one to read; copy nothing from OWL, OpenDrop, nekodrop or itlwm (GPL). The known danger is nekodrop issue 346: received frames written over other programs' memory after the driver's host died. Sources that may be ported with their notices: OpenBSD if_iwx.c (ISC), iwlwifi (BSD-3-Clause option).
