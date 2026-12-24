---
id: LOG-acb47cfbfa51
type: log
title: "First Linux build of the archive (omarchy, release.Dockerfile, ea841b14) fails: the configure"
created: 2026-12-24T12:22:01Z
author: orchestrator
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 15
schema: 4
version: 1
---

 script of Unicorn 2.1.5 stops without pkg-config (qemu/configure:1251), config-host.h is never made, and every C file fails on it. GitHub's Linux job builds in the same image. Fix: pkg-config in the image.
