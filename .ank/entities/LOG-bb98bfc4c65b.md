---
id: LOG-bb98bfc4c65b
type: log
title: "Correction of the entry on the Mac model: it is not shown to be the cause. On 2026-12-24 at 09:49 a"
created: 2026-12-24T08:52:58Z
author: orchestrator
scope:
  - rust/crates/compote/src/auth/**
  - rust/crates/compote-anisette/**
about: TASK-38444ba5d656
seq: 10
schema: 4
version: 1
---

 real login on Linux as MacBookPro17,1, with a new identity, was refused with -29004 at the first request too. One request per case could not tell a model from chance. Others measured that Apple refuses about half of the new identities and never changes its answer for one: 21 of 55 (github.com/paulstraw/slashplayed/pull/198), 49 of 90, and 13 of 24 as MacBookPro17,1 (github.com/cartouche-app/Cartouche/pull/592); not reproduced here. compote now tries up to 6 identities in one login, only for a refusal of the first request and before any two-factor code; a saved identity is tried first, whatever its model. Tests, one run on Windows: compote 356, compote-anisette 41+3+1 passed, 0 failed. Not verified: the retry against Apple, a whole login.
