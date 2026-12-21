---
id: TASK-0cad848b643d
type: task
slug: research-compote-downloads-xcode-xip-from-apple
title: "Research: compote downloads Xcode.xip from Apple with the user's login"
created: 2026-12-21T10:23:59Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  The task log answers, with requests tried against Apple: whether a pinned Xcode.xip can be downloaded from developer.apple.com (or download.developer.apple.com) using the session compote already gets from GrandSlam login, which cookies or tokens it needs, whether a free account is allowed, and whether range requests let compote extract the SDK while streaming; credentials go only to Apple (ADR-3c99) and nothing is redistributed; ends with a go or no-go and the follow-up task if go.
criteria_by: creator
schema: 4
version: 1
---

Follows ADR-4d50 (proposed 2026-12-21): compote needs nothing installed beside it.
