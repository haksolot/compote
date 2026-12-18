---
id: TASK-ecb9f2475a14
type: task
slug: discover-wi-fi-devices-with-mdns
title: Discover Wi-Fi devices with mDNS
created: 2026-12-18T20:45:18Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-device/**
blocked_by: [TASK-4fe6863e9a1d]
done_criteria: |
  compote-device lists iPhones advertised on the local network (_apple-mobdev2._tcp) that have a stored pairing record, with their UDID and IP address, as JSON; an explicit --host <ip> bypasses discovery; parsing of the mDNS records is unit-tested; verified on the user's network.
criteria_by: creator
verify: [rust-test]
method: tdd
schema: 4
version: 1
---
