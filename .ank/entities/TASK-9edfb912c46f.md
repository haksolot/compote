---
id: TASK-9edfb912c46f
type: task
slug: watchos-feasibility-install-a-free-profile-watch
title: "watchOS feasibility: install a free-profile watch app directly on the watch"
created: 2026-12-19T11:22:10Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: []
done_criteria: |
  The task log answers, with the commands run against the Watch4,1 on watchOS 10.6.2: whether compote-device can reach the watch directly (Developer Mode on, network pairing through RemotePairing or CoreDevice, as Xcode does) without a Mac, and whether a watch app signed with the free-account profile from TASK-2cfa installs and launches that way; if it does, the exact pairing and install steps; if not, the error and what would be needed instead. Free App IDs used are recorded.
criteria_by: creator
proof:
  - type: commit
    ref: e3979452
    criteria: 86eb55bb701f
    via: submitted
schema: 4
version: 11
---

TASK-2cfa showed that watchOS rejects free-profile apps arriving from the iPhone (MIInstallerErrorDomain 111, 'free profile not allowed from this source'). The user chose (2026-12-19) to research the direct path before deciding: if it works, a new ADR supersedes ADR-bcee's 'only through the paired iPhone'. Device task: only one agent at a time uses the iPhone and watch. Hello.dev was uninstalled to free a slot; Twidget and Hello remain.
