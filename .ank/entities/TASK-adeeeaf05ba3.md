---
id: TASK-adeeeaf05ba3
type: task
slug: research-read-the-iphone-s-notifications-from-co
title: "Research: read the iPhone's notifications from compote over Bluetooth"
created: 2026-12-22T12:35:33Z
author: seanl@sean-laptop
status: open
scope:
  - rust/crates/**
  - docs/**
blocked_by: []
done_criteria: |
  The task log records, from tries with a real iPhone: whether a prototype reads the notifications (app, title, text) through Apple's ANCS service over Bluetooth LE on Linux with BlueZ and on Windows with its own Bluetooth API, what has to be paired and allowed on the iPhone, whether it reconnects by itself, and which actions (dismiss, answer) ANCS gives; nothing read is written to a file or a log unless the user asks; an ADR is proposed, or the task says why it is not worth it.
criteria_by: creator
schema: 4
version: 1
---

Asked by Sean on 2026-12-22. ANCS is public and made for accessories; existing Linux clients to read first: ancs4linux and its forks, ancs-bridge. No Windows client was found by a search on 2026-12-22. An iOS app can't read the notifications of the others, so the companion app is no way in.
