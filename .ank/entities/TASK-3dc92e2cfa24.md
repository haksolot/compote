---
id: TASK-3dc92e2cfa24
type: task
slug: flaky-swift-test-helperlogstests-cancellingthere
title: "Flaky Swift test: HelperLogsTests.cancellingTheReaderStopsTheHelper"
created: 2026-12-19T16:09:10Z
author: claude-compote
status: closed
scope:
  - swift/Tests/XToolTests/**
  - swift/Sources/XToolSupport/**
blocked_by: []
done_criteria: |
  The cause of HelperLogsTests.cancellingTheReaderStopsTheHelper failing intermittently on the CI Swift (x86_64) job (NSCocoaErrorDomain 260: the helper's pid file under /tmp does not exist yet, HelperLogsTests.swift:62) is identified and fixed, and the test passes 50 times in a row locally and on the CI Swift jobs.
criteria_by: creator
method: diagnose
schema: 4
version: 4
---

Failed on 2026-12-19 in CI run 50494577624 (branch task/sign-windows) and run 50507813013 (PR #4), on branches that touched no Swift code. Likely a race: the test reads the pid file before the helper has written it.
