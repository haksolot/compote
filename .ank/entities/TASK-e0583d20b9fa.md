---
id: TASK-e0583d20b9fa
type: task
slug: rust-compote-watch-apps-and-app-clips-of-xcode-p
title: "Rust compote: watch apps and App Clips of Xcode projects"
created: 2026-12-23T01:12:31Z
author: worker-b08c
status: open
scope:
  - rust/crates/compote/src/xcode/**
blocked_by: []
done_criteria: |
  A made-up Xcode project whose iPhone app embeds a watch app builds with the Rust compote with the watch app in Watch/, once the watchOS platform is extracted; an App Clip builds or stops with its name.
criteria_by: creator
schema: 4
version: 1
---

Today both stop the build when the app depends on them. Needs the watchOS platform of TASK-6f12.
