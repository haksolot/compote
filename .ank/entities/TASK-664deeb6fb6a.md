---
id: TASK-664deeb6fb6a
type: task
slug: one-line-installer-for-prebuilt-releases
title: One-line installer for prebuilt releases
created: 2026-12-18T20:45:52Z
author: haksolot@omarchy
status: done
scope:
  - scripts/**
  - docs/**
  - README.md
blocked_by: [TASK-3777de5a7787]
done_criteria: |
  curl -fsSL <raw URL of scripts/get.sh> | sh downloads the latest release for the machine's architecture, verifies it against SHA256SUMS, refuses on mismatch, installs it under ~/.local like install.sh, and prints the next steps; COMPOTE_VERSION pins a version; README and docs/installation.md lead with it; tested on a clean container for x86_64.
criteria_by: creator
method: tdd
proof:
  - type: commit
    ref: 9ee996b
    criteria: bbcf71b10ff9
    via: submitted
schema: 4
version: 3
---
