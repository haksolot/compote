---
id: TASK-4b1ea0b756a8
type: task
slug: releases-carry-compote-awdl-beside-compote
title: Releases carry compote-awdl beside compote
created: 2026-12-22T22:44:22Z
author: worker-cd6f
status: open
scope:
  - scripts/**
  - .github/workflows/**
blocked_by: [TASK-cd6f131aaa48]
done_criteria: |
  The Linux archive of a release and scripts/install.sh put compote-awdl in the directory of the Rust compote, where compote setup --airdrop reads it; the check of the release fails when it is missing.
criteria_by: creator
schema: 4
version: 1
---

compote setup --airdrop (TASK-cd6f) reads the helper beside its own executable and nowhere else, since root gives that file rights. Releases today build compote-device and the Swift compote only.
