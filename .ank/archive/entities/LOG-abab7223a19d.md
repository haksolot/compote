---
id: LOG-abab7223a19d
type: log
title: "Corrects LOG-c7888e24beec: the cause is known, and it is the test's, not get.ps1's. Microsoft"
created: 2026-12-24T12:05:24Z
author: worker-e8dd
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 12
schema: 4
version: 1
---

 Defender takes the command line 'powershell.exe -NoProfile -Command irm <address>/get.ps1 | iex' for Trojan:Win32/Commando.B!ml (Get-MpThreatDetection, at the times of the failures) and refuses the start: CreateProcess gives error 5, also with the full path under SystemRoot, while another command starts. Windows PowerShell 5.1 then tries again through 'WINDOW~1\v1.0\powershell.exe <the whole command line>', and the pipe is run by that outer shell, line by line. No shim: powershell.exe resolves to one path only. Reproduced 15 times in 30, all in the second half. Fix: the line is in a script file started with -File, in clear; no encoding, no exclusion in Defender. 8 runs of 8 passed (36 checks each, 5.1 and 7), no new detection. README and docs have the user type the line in an open terminal, which starts no such process; a user who runs powershell -Command "irm ... | iex" can be refused by Defender.
