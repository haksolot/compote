---
id: TASK-09b7bdf7f84c
type: task
slug: wi-fi-a-dozing-iphone-is-reported-as-not-found
title: "Wi-Fi: a dozing iPhone is reported as not found"
created: 2026-12-19T00:47:37Z
author: claude-compote
status: in_progress
scope:
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  After the iPhone has been idle with its screen off for a few minutes (cable unplugged, same network), compote-device --wifi name reaches it, as compote devices did seconds before; the cause is measured and logged; a test pins the fix.
criteria_by: creator
method: diagnose
schema: 4
version: 2
---

Observed 2026-12-19 01:50 while testing the v0.1.0 archive: compote dev --env dev selected the iPhone over Wi-Fi (devices answered), built and signed for ~2 min, then install failed with '00008130-… wasn't found on the local network'. Right after, devices --transport wifi answered in 1.7 s and TCP 192.168.1.18:49152 was open. Suspect: locate() probes the last address with a single 1.5 s connect (PROBE_TIMEOUT) and the iPhone's Wi-Fi takes longer to wake; mDNS doesn't answer while it sleeps. Not yet measured.
