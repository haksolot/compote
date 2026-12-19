---
id: TASK-acaa0996152d
type: task
slug: compote-sign-extension-entitlements-are-dropped
title: "compote-sign: extension entitlements are dropped on Windows"
created: 2026-12-19T13:40:51Z
author: haksolot@omarchy
status: in_progress
scope:
  - rust/crates/compote-sign/**
blocked_by: []
done_criteria: |
  On Windows, sign_app applies each nested bundle's entitlements: the scope compote-sign gives apple-codesign for a bundle path matches the path apple-codesign builds for that nested bundle on every platform; a regression test covers the scope built for a nested bundle path, and the CI Rust job passes on ubuntu, windows and macos, including the sign_fixture test that failed on windows-2025 in run 50493271208.
criteria_by: creator
method: diagnose
schema: 4
version: 2
---

Found by PR #3's CI (run 50493271208, Rust windows-2025): sign_fixture.rs:133 signs_an_app_and_its_extension gets None for the extension's entitlements. Cause found by the orchestrator: apple-codesign 0.29 (bundle_signing.rs ~l.218-244) names nested bundles with OS path strings, so 'PlugIns\Widget.appex' on Windows, and looks up settings.as_nested_bundle_settings(rel) with that string; compote-sign's bundle_scope (src/lib.rs:317) gives SettingsScope::Path('PlugIns/Widget.appex'), which never matches on Windows. Likely fix: build the scope by joining the '/'-separated parts with std::path::MAIN_SEPARATOR_STR.
