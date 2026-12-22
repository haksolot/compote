---
id: TASK-995c7c3acd65
type: task
slug: compote-files-read-and-write-the-data-of-an-app
title: "compote files: read and write the data of an app"
created: 2026-12-22T12:23:33Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  compote files list, pull and push reach the data container of an app installed with a development signature, and the shared documents of an app that offers them, over USB and Wi-Fi; an app that gives access to neither is a clear error; push never replaces a file without --force; names from the device can't leave the destination directory; unit tests cover it; docs/commands.md describes it; checked on a real iPhone with a compote app, recorded in the task log.
criteria_by: creator
schema: 4
version: 1
---

house_arrest vend_container and vend_documents, or CoreDevice file_service, both in vendor/idevice. compote photos (TASK-b1ee) has the copying code to share. Asked by Sean on 2026-12-22.
