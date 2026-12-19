---
id: LOG-975a8da92c3a
type: log
title: Local run of scripts/build-release.sh v0.1.0 in scripts/release.Dockerfile (on swift/Dockerfile
created: 2026-12-19T00:48:21Z
author: claude-compote
scope:
  - .github/workflows/**
  - scripts/**
  - docs/**
  - README.md
about: TASK-3777de5a7787
seq: 1
schema: 4
version: 1
---

 dev, Ubuntu 22.04): dist/compote-0.1.0-linux-x86_64.tar.gz, 79 MB (209 MB unpacked, 58 bundled libraries, rpath $ORIGIN/lib). In a bare ubuntu:22.04 container (no swift, no cargo): compote --version = 'compote v0.1.0', doctor --no-devices printed its report and exited 1 (3 problems: Swift, login, SDK), compote-device --version ok. On the Arch host the unpacked archive built, signed and packaged Hello (compote dev --env dev); its Wi-Fi install then hit the dozing-iPhone defect, filed as a new task.
