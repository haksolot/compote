---
id: TASK-ebed6a5f32dd
type: task
slug: no-identifier-of-a-real-device-enters-the-public
title: No identifier of a real device enters the public repository
created: 2026-12-22T22:50:41Z
author: orchestrator
status: done
scope:
  - scripts/**
  - .githooks/**
  - .github/workflows/ci.yml
blocked_by: []
done_criteria: |
  A script fails when the tracked files, or the commits about to be pushed with their messages, hold a UDID that is neither made up nor published before the script existed; a pre-push hook and CI run it; each case is tried on a throwaway repository and recorded in the task log.
criteria_by: creator
proof:
  - type: commit
    ref: 05a4b4d
    criteria: f83e8ba2c53f
    via: submitted
schema: 4
version: 3
---
