---
id: TASK-ba081af38a9b
type: task
slug: mirror-feasibility-drive-the-iphone-with-hid-inp
title: "Mirror feasibility: drive the iPhone with HID input during the stream"
created: 2026-12-19T10:55:58Z
author: haksolot@omarchy
status: done
scope:
  - rust/crates/compote-device/**
blocked_by: [TASK-1d2ac30cc990]
done_criteria: |
  While a display stream from the mirror experiment is active, compote-device sends through idevice's core_device hid: a tap that opens an app on the home screen, a drag that scrolls, the home and lock buttons, and typed text into a text field, each observed on the iPhone; the task log records the commands, the coordinate system HID expects against the video's pixels, the latency, what fails without an active stream, and the result, or why it can't work.
criteria_by: creator
proof:
  - type: commit
    ref: 9340947af6f939be1c0d11e12a35bc35ac31cfa0
    criteria: d50976642585
    via: submitted
schema: 4
version: 4
---
