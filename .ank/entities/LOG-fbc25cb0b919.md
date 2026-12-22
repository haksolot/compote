---
id: LOG-fbc25cb0b919
type: log
title: "To compare byte for byte: compote install signs a temporary copy and deletes it, so the build"
created: 2026-12-22T13:08:27Z
author: worker-3963-fetch
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-39635a28d3c8
seq: 4
schema: 4
version: 1
---

 directory is NOT what was installed; compote dev signs compote/<App>.app in place, so that one is. Neither strips: the executable keeps its symbol table. The DWARF stays in the .o files of the build, so a .dSYM needs dsymutil on the computer that built the app.
