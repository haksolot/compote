---
id: LOG-96c85aba772b
type: log
title: "A test can't reach Apple: compote_anisette::not_in_a_test() refuses in a test program (its folder"
created: 2026-12-24T12:06:59Z
author: worker-e8dd
scope:
  - rust/**
  - swift/**
  - scripts/**
  - .github/workflows/**
  - docs/**
  - README.md
about: TASK-e8dd116e653f
seq: 13
schema: 4
version: 1
---

 is cargo's deps) and in a program started by one (it inherits CARGO_BIN_EXE_*). Called before the download of Apple's files, before provisioning, and in LocalAnisette::start, which every login and developer service of compote goes through. Two tests, seen to fail with the guard off, behind a proxy where nothing listens (error 10061), so nothing left the computer. Not covered: code that would call isideload without LocalAnisette.
