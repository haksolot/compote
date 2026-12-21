---
id: TASK-aa0339bb57ba
type: task
slug: asset-catalogs-render-svg-without-rsvg-convert
title: Asset catalogs render SVG without rsvg-convert
created: 2026-12-21T10:24:00Z
author: seanl@sean-laptop
status: open
scope:
  - rust/**
  - swift/Sources/**
  - docs/**
blocked_by: []
done_criteria: |
  compote compiles an asset catalog with SVG images with no rsvg-convert installed, rendering them in-process (a Rust SVG renderer such as resvg, linked into compote), with output checked against the current rsvg-convert path on the repository's fixtures.
criteria_by: creator
verify: [rust-test]
schema: 4
version: 1
---

Follows ADR-4d50 (proposed 2026-12-21): compote needs nothing installed beside it.
