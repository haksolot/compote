---
id: ADR-cbd0377d77c4
type: adr
slug: unicorn-stays-out-of-compote-in-a-small-gpl-prog
title: Unicorn stays out of compote, in a small GPL program beside it
created: 2026-12-24T10:32:29Z
author: orchestrator
status: accepted
scope:
  - rust/**
  - scripts/**
constraint: |
  compote and compote-device link no library under the GPL; Unicorn runs only in a separate program under GPL-2.0 whose dependencies are compatible with it, which compote starts and talks to as a separate process, and which every archive carries with its licence and the way to its complete source.
ratified: 9640427027ab
anchor: e8072ad25629692fd81b0325c33b86dcb2c1c076
verified:
  - by: seanl@sean-laptop
    at: 2026-12-24T10:32:32Z
schema: 4
version: 2
---

Decided by Sean on 2026-12-24, instead of putting whole archives under the GPL (ADR-b5ae, rejected). Linked into compote, Unicorn (GPL-2.0) would impose its licence on the whole program, beside libraries under Apache-2.0 alone, which the FSF holds incompatible with GPL version 2. Downloading it at run time and loading it into compote, as 0.1.0 did, leaves the question open. A separate program does one thing, running Apple's code that makes login headers, and keeps the network, the login and the files in compote. Not legal advice.
