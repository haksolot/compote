---
id: TASK-b1ee3af78d44
type: task
slug: compote-photos-list-and-copy-the-photo-library
title: "compote photos: list and copy the photo library"
created: 2026-12-22T11:35:54Z
author: seanl@sean-laptop
status: done
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  compote photos list prints the photos and videos under DCIM with date and size, filtered by --since and --limit, and compote photos pull <directory> copies them with their modification date, skips a file already copied with the same size, writes through a temporary name so an interrupted copy leaves no truncated file, and never writes to or deletes from the device; unit tests cover selection, skipping and names that would leave the directory; docs/commands.md describes both; one pull is checked on a real iPhone over USB with file hashes compared to the device's, recorded in the task log.
criteria_by: creator
proof:
  - type: commit
    ref: 74e042d70c34b52bfa6670ba0bb13cdbcb3b965f
    criteria: 86e2e8282131
    via: submitted
schema: 4
version: 5
---

AFC serves /DCIM on the media directory (vendor/idevice services/afc). Photos kept only in iCloud are not on the device: say so in the docs. Lot 1 of what Sean asked on 2026-12-22.
