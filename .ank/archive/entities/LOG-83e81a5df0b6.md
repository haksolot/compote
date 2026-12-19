---
id: LOG-83e81a5df0b6
type: log
title: "Clauses: (1) latest release resolved, (2) archive chosen by uname -m (x86_64/aarch64, arm64 mapped,"
created: 2026-12-19T11:18:38Z
author: claude-w-664d
scope:
  - scripts/**
  - docs/**
  - README.md
about: TASK-664deeb6fb6a
seq: 1
schema: 4
version: 1
---

 other refused), (3) checked against the release's SHA256SUMS, (4) mismatch or missing line refuses and installs nothing, (5) installs to $PREFIX/lib/compote + bin link like install.sh, (6) prints next steps, (7) COMPOTE_VERSION pins, (8) README+installation.md lead with it, (9) clean ubuntu container x86_64. Reading of ADR-3c99: it governs third-party downloads; compote's own release from github.com/haksolot/compote is first-party, so checking against the release's SHA256SUMS (as the criterion says) satisfies it; the hash travels over TLS from the same release. Tests: scripts/test-get.sh against a local fake release server (python3 http.server with a /latest redirect).
