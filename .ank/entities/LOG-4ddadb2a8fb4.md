---
id: LOG-4ddadb2a8fb4
type: log
title: "Sean, 2026-12-22: compote must not depend on an outside project for AirDrop, and it must work on"
created: 2026-12-22T14:49:10Z
author: seanl@sean-laptop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 3
schema: 4
version: 1
---

 Windows as on Linux. So owly and nekodrop are sources to learn from, within their licences (MIT, GPL-2.0), not components. Seen on Sean's Windows PC the same day: netsh says that the AX201's driver (22.130.0.5) does not support monitor mode, which the AWDL implementations read here need for raw frames; nekodrop gets round it by replacing the driver.
