---
id: TASK-dba9e5cc6458
type: task
slug: compote-dev-on-every-connected-device-at-once
title: compote dev on every connected device at once
created: 2026-12-21T12:26:09Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
blocked_by: []
done_criteria: |
  compote dev --all (and --udid repeated) builds once, signs with every device registered, installs and launches on all reachable devices (USB and Wi-Fi) in parallel, and streams their logs prefixed by device name, with one device failing not stopping the others; verified with at least an iPhone and a second device, recorded in the task log.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 1
---

Proposed on 2026-12-21 to test several screen sizes (iPhone, iPad) in one run.
