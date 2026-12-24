---
id: LOG-c7888e24beec
type: log
title: "OPEN DEFECT, cause unknown: scripts/test-get.ps1 failed in 2 of 8 runs under Windows PowerShell 5.1"
created: 2026-12-24T11:44:05Z
author: worker-e8dd
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 10
schema: 4
version: 1
---

 (2026-12-24; one of the 2 was alone, the other beside a second run). In the failed run whose output was kept, every case failed from the first one: the position line of the error shows 'powershell.exe -NoProfile -Command irm <address>/get.ps1 | iex' as the script itself, so iex got get.ps1 line by line from a nested PowerShell. 20 probes of the same nesting without the download did not show it. Not known: whether a user's own irm | iex can meet it.
