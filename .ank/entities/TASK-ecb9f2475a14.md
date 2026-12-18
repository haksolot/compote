---
id: TASK-ecb9f2475a14
type: task
slug: discover-wi-fi-devices-with-mdns
title: Discover Wi-Fi devices with mDNS
created: 2026-12-18T20:45:18Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: [TASK-4fe6863e9a1d]
done_criteria: |
  compote-device lists the iPhones advertised on the local network as _remotepairing._tcp that match a stored Remote Pairing record (identified through the advertised authTag and the record's alt_irk, not by MAC address, which iOS randomizes), with their UDID, host and port, as JSON; an explicit --host bypasses discovery; record matching is unit-tested; verified on the user's network.
criteria_by: creator
verify: [rust-test]
method: tdd
proof:
  - type: test
    ref: local/2a154a2ad11e@e55e78e
    tree: scope/4af8475e7876
    criteria: 813902bcc72b
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 4
---
