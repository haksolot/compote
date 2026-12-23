---
id: LOG-9d71d3a4fdf7
type: log
title: The init request with a made-up address (example.com), 2026-12-23 at 22:59, once from Windows and
created: 2026-12-23T21:59:46Z
author: orchestrator
scope:
  - rust/crates/compote/src/auth/**
  - rust/crates/compote-anisette/**
about: TASK-38444ba5d656
seq: 5
schema: 4
version: 1
---

 once from omarchy at the same moment, same home network, each with a new identity in a throwaway config: both get the same answer, -1 "Unexpected response from IDMS Server", and neither gets -29004. The reporters who are not refused get that same -1 with a made-up address. So Linux is not refused as such 19 minutes after Sean's -29004 there. Not shown: that a real address gets through now. Next: one more real login on omarchy, at least some hours later, with nothing changed.
