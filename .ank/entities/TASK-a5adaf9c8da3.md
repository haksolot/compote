---
id: TASK-a5adaf9c8da3
type: task
slug: compote-mirror-record-save-a-session-s-video-and
title: "compote mirror --record: save a session's video and input"
created: 2026-12-19T11:35:33Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote-mirror/**
  - docs/**
blocked_by: [TASK-f0978f61faac]
done_criteria: |
  compote mirror --record <dir> writes the device stream remuxed without re-encoding into <dir>/screen.mp4 and every input line sent (SPEC-2677) into <dir>/input.jsonl with its time from the start of the video, plus <dir>/session.json (device, iOS version, app in front if known, start time); tests cover the input log format and timing; a session recorded on the real iPhone plays in a standard player with the inputs lining up with the video, recorded in the task log; docs/commands.md documents it.
criteria_by: creator
method: tdd
schema: 4
version: 2
---
