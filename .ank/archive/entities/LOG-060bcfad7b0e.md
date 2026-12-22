---
id: LOG-060bcfad7b0e
type: log
title: "Where it is asked: inside ensure_ddi / ensure_ddi_rsd, which now require a Consent, so no caller"
created: 2026-12-22T22:22:47Z
author: worker-c23f
scope:
  - rust/crates/compote-mirror/**
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-c23fb3543d42
seq: 3
schema: 4
version: 1
---

 can mount without it; between the check that the image is mounted and the download. compote dev asks before signing and installing, compote fetch before touching the app's container; dev --watch stops on a no instead of asking at each save. Picking a device from compote's list of several is not consent: the list doesn't say the image gets mounted. The question goes to stderr and is asked only if stdin and stderr are both terminals; otherwise the command fails and gives --udid <udid>.
