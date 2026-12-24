---
id: LOG-e9df1f620fbf
type: log
title: THE UPDATE, from the log of the trial of 2026-12-24 (nothing tried on a device since). Commits
created: 2026-12-24T11:17:43Z
author: worker-6f12
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-00bd8a69ab7d
seq: 5
schema: 4
version: 1
---

 6df6d3fc and 3ed77eed.
WHAT THE LOG SHOWS
1. No profile is removed. misagent lists the same 4 profiles, same UUIDs, four times: while the iOS app is staged, before its placeholder, before it is applied, and after. Neither compote, idevice's installer nor isideload's calls misagent to remove one.
2. The trust is lost for less than a second, in the middle of the iOS app's update: after installd starts to apply the staged update and moves the new bundle in place, and before it is registered again. appconduitd asks installd for the app's metadata, says that the watch app is no longer trusted and removes it from the watch; in the same second, once the app is registered, it says 'updated and trusted' and skips its own update, since the watch no longer has the app.
3. The iPhone's own install, which it cancels then, was 49 s old: it began the second the run before failed. That run met it: IXErrorDomain 48.
INFERRED, NOT SHOWN: what wakes profileTrustChanged is a new profile on the iPhone. Each run of compote asks Apple for one; the log counts 4 profiles after 4 runs. If so, an update signed with the profile the iPhone already has would not wake it, and the watch's data would stay. compote dev --watch already does that: it signs each save with the profiles of the first install. The trial that tells, with no new code: count on the watch, save a file under dev --watch, look at the count. If it holds, compote can keep a profile for some days; not written, as nothing proves it yet. Even then the iPhone starts its own install of the changed watch app: the wait below stays needed.
ORDER: the iOS app first, then the watch, as before. Watch first: the removal comes after, on the app just installed. iOS app without Watch/: appconduitd has a path for removed apps beside the updated ones (removedApps in noteNewApps), so the watch app would likely be removed too; not tried, not to be tried on data that matters.
WHAT COMPOTE DOES: on IXErrorDomain 48 (held) or 24 (uninstalled meanwhile), it says one line, waits 5 s and sends the app again, for 3 minutes at most. It looks the app up no sooner than 10 s after the start of its install, and installs it again if it is gone. The iPhone's removal took 3 s in the log. An update can still erase the watch app's data: docs/commands.md says so.
ERROR TEXT: the meaning, then domain, code and sentence of Apple's first and last errors, 300 characters at most.
COMPOTE DEV: a watch that fails is said, the iOS app is launched, the watch's error is said again at the end and the exit code is 1; --watch tries again at each save, and ends with 1 if the last try failed. No terminal and no --trust-watch, or a 'no' to the question: an error at once. Ctrl-C on the watch: at once too.
TESTS: 5 new on the fake iPhone and watch (held, never released, removed during and after compote's install, Ctrl-C while waiting, Apple's text), seen to fail before the code; 2 in compote dev, seen to fail with the rule broken.
