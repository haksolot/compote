---
id: TASK-3f0a8c9eab68
type: task
slug: compote-test-build-and-run-xctest-and-ui-tests-o
title: "compote test: build and run XCTest and UI tests on the device"
created: 2026-12-19T10:56:10Z
author: haksolot@omarchy
status: open
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
blocked_by: [TASK-888fff63aafe, TASK-30c98f7bc934, TASK-14c5ea267528]
done_criteria: |
  compote test builds the package's test targets (unit and XCUITest) into a runner app, signs, installs and runs them on the selected device over USB or Wi-Fi, prints each test's result and failure message, and exits non-zero when a test fails; tests cover test discovery and result reporting; on a real iPhone a project with a passing and a failing test gives the expected output and exit code, recorded in the task log, and docs/commands.md documents test.
criteria_by: creator
method: tdd
schema: 4
version: 2
---
