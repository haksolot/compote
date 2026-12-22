---
id: TASK-fff74d75146a
type: task
slug: compote-airdrop-the-loopback-tests-fail-when-ano
title: "compote-airdrop: the loopback tests fail when another local program tries their port"
created: 2026-12-22T22:44:20Z
author: worker-cd6f
status: open
scope:
  - rust/crates/compote-airdrop/tests/**
blocked_by: []
done_criteria: |
  The tests of compote-airdrop that listen on a loopback port pass while another local program connects to every new port and sends it an HTTP request: 20 runs in a row with such a program running.
criteria_by: creator
schema: 4
version: 1
---

Seen on 2026-12-22 on Linux: sends_a_file_of_50_mb_and_a_link (tests/transfer.rs) failed in 4 runs of 15. The receiver's result it reads is that of a foreign connection: Tls(InvalidMessage(InvalidContentType)). A developer tool on that computer sends GET / to each new loopback port within a second (seen with a bare listener). The code of the transfer is as on main; only the test takes the first result for its own.
