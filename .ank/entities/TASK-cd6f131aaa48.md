---
id: TASK-cd6f131aaa48
type: task
slug: linux-radio-for-awdl-through-nl80211-given-back
title: Linux radio for AWDL through nl80211, given back whatever happens
created: 2026-12-22T15:06:09Z
author: worker-c9c0-airdrop
status: in_progress
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - rust/Cargo.toml
  - rust/Cargo.lock
  - docs/**
blocked_by: [TASK-15f775be5022]
done_criteria: |
  On Linux, a helper that holds only CAP_NET_ADMIN and CAP_NET_RAW opens the AWDL link on a card listed as tested and refuses any other with its reason; compote sets the helper up once, as ADR-4d50 allows, and the user needs no root afterwards; with the kernel's simulated radios (mac80211_hwsim) two computers exchange IPv6 over AWDL; after a normal end, a kill -9 and a restart, no interface of compote's is left and the Wi-Fi is connected again; the bands are never switched while the card is connected.
criteria_by: creator
schema: 4
version: 2
---

Not to be claimed before Sean accepts ADR-26538353b36b. Sources: the log of TASK-c9c090bf73db. owly (MIT) is the one to read; copy nothing from OWL, OpenDrop, nekodrop or itlwm (GPL). Open risk: owly issue 123, a kernel panic about 1 start in 4 on an AX201 (kernel 7.3.4, not the LTS one). Cards that need hostapd are left out.
