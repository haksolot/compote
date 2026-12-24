---
id: ADR-b5aefac81612
type: adr
slug: release-archives-contain-unicorn-and-are-distrib
title: Release archives contain Unicorn, and are distributed under the GPL version 2
created: 2026-12-24T10:25:15Z
author: worker-e8dd
status: rejected
scope:
  - scripts/**
  - .github/workflows/**
constraint: |
  An archive of compote that contains Unicorn is distributed under the terms of the GPL version 2, and carries its text, the address of the sources of that tag, and the licence of every library compiled in.
schema: 4
version: 2
---

Found by TASK-e8dd. Unicorn (GPL-2.0) is linked statically into the Rust compote; 0.1.0 downloaded it at run time and did not distribute it. Open, for Sean: some libraries in the same program are under Apache-2.0 alone (bytesize, flagset, rpassword, rtoolbox, sync_wrapper, zopfli) or partly (ring, aws-lc), and the FSF holds Apache-2.0 incompatible with GPL version 2 only. Which files of Unicorn are version 2 only was not checked. The alternative is a separate GPL program for Anisette, beside compote, that compote runs. Not legal advice.
