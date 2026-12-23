---
id: TASK-e3815ed89dd2
type: task
slug: a-free-apple-id-at-its-limit-of-10-app-ids-can-r
title: A free Apple ID at its limit of 10 App IDs can reuse one it no longer needs
created: 2026-12-23T01:21:01Z
author: orchestrator
status: in_progress
scope:
  - rust/crates/compote/**
  - docs/**
blocked_by: []
done_criteria: |
  When Apple refuses a new App ID because of the weekly limit (error 9120), compote says when the next one can be made if Apple tells, and lists the App IDs that compote made on this account and that no app on the reached device uses; the user can choose one, once or for the project, and the app is signed, installed and launched under it, extensions included; without a terminal it stops and names the option to pass; it never picks one by itself, never replaces an app that is on the device without saying so and being told yes, and says that other devices may still have an app under that identifier; a capability that the reused App ID lacks or has too many of is handled or named; an install that would pass the limit of 3 apps of a free account is explained the same way; tests cover the choice without a network; seen on the real account and iPhone.
criteria_by: creator
schema: 4
version: 2
---

Sean asked for it on 2026-12-23. Seen that day: 'Developer error 9120: Your maximum App ID limit has been reached. You may create up to 10 App IDs every 7 days.' while installing the Xcode examples. Editing PRODUCT_BUNDLE_IDENTIFIER by hand to three App IDs of old test apps, one of them a widget's, made both examples install and run. 'compote ds identifiers list' already lists them; 'compote-device apps' says what is installed.
