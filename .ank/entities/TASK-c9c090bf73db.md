---
id: TASK-c9c090bf73db
type: task
slug: research-native-airdrop-with-an-iphone-from-linu
title: "Research: native AirDrop with an iPhone from Linux and Windows"
created: 2026-12-22T14:32:51Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/**
  - docs/**
blocked_by: []
done_criteria: |
  The task log records, with sources: what radio and discovery AirDrop uses on current iOS (AWDL, Wi-Fi Aware, Bluetooth LE, a common network, the internet) and since which version; for each, what a Linux and a Windows computer can do with it, on which Wi-Fi cards, and what it costs the Wi-Fi connection; which open implementations work with iOS 26 or 27, their licence and whether they are maintained; what the receiver has to allow (Everyone for 10 minutes, contacts). When a way looks possible on a machine Sean has, one file is sent each way with a real iPhone, or the reason it fails is recorded. An ADR proposes to do it, on which systems, or not to.
criteria_by: creator
schema: 4
version: 3
---

Asked by Sean on 2026-12-22, beside TASK-dc0c (the share sheet of the companion app), which stays the way that works with any card. Nothing is installed on Sean's machines without asking.
