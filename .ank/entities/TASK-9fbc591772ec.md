---
id: TASK-9fbc591772ec
type: task
slug: rust-compote-devices-launch-logs-and-crashes-sub
title: "Rust compote: devices, launch, logs and crashes subcommands"
created: 2026-12-18T20:46:17Z
author: haksolot@omarchy
status: done
scope:
  - rust/**
blocked_by: [TASK-578b955f6642, TASK-d960024fae94]
done_criteria: |
  compote-device's device code is a library crate used by both the compote-device binary and the Rust compote binary; Rust compote offers devices, launch, logs and crashes with the same options and output as the Swift ones, over USB and Wi-Fi; verified side by side with the Swift implementation on the user's iPhone and recorded in the task log; builds on the three CI platforms.
criteria_by: creator
verify: [rust-test]
proof:
  - type: test
    ref: local/7b00a2b5139e@bc40c7a
    tree: scope/0ecba621ac13
    criteria: 2b1fc35ab019
    verifier: rust-test@69cbd69fd05b
    via: verifier
schema: 4
version: 3
---
