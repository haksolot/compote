---
id: TASK-c9c090bf73db
type: task
slug: research-native-airdrop-with-an-iphone-from-linu
title: "Research: native AirDrop with an iPhone from Linux and Windows"
created: 2026-12-22T14:32:51Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/**
  - docs/**
blocked_by: []
done_criteria: |
  The task log records, with sources: what radio and discovery AirDrop uses on current iOS; for each, what a Linux and a Windows computer can do with it, on which Wi-Fi cards, and what it costs the Wi-Fi connection; what the receiver has to allow; and, for an implementation of compote's own that needs no outside project, the ways to send and receive raw Wi-Fi frames on Windows and on Linux (the built-in card, a USB adapter driven by compote), with for each the hardware, rights, driver, firmware and licence it needs, its risk for the computer's Wi-Fi, and how to undo it. An ADR proposes one way for both systems, or not to do it, and the tasks that follow from it.
criteria_by: creator
proof:
  - type: commit
    ref: 34848cdc2bd8c439b18d552cdfdb4a4022853a96
    criteria: 8d6ead6ac2b1
    via: submitted
schema: 4
version: 10
---

Asked by Sean on 2026-12-22, beside TASK-dc0c (the share sheet of the companion app), which stays the way that works with any card. Nothing is installed on Sean's machines without asking.
