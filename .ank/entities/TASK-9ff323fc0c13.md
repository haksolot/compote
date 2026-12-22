---
id: TASK-9ff323fc0c13
type: task
slug: companion-app-research-nfc-tags-read-from-compot
title: "Companion app research: NFC tags read from compote"
created: 2026-12-22T11:36:41Z
author: seanl@sean-laptop
status: closed
scope:
  - rust/crates/**
  - docs/**
blocked_by: [TASK-240b5c7411a4]
done_criteria: |
  Apple's table of capabilities (developer.apple.com/help/account/reference/supported-capabilities-ios, read on 2026-12-22) gives NFC Tag Reading to the paid programs only, not to a free account, which is what Sean has. So the task log records either, once Sean has a paid membership, an NDEF tag read and one written by the iPhone through the companion app and printed by compote; or, without one, tags read and written by compote through a USB NFC reader on the computer, on Linux and Windows. What is out of reach (payment cards, reading in the background) is documented.
criteria_by: creator
schema: 4
version: 3
---

Lot 2 of what Sean asked on 2026-12-22.
