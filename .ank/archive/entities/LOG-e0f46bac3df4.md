---
id: LOG-e0f46bac3df4
type: log
title: "Device part verified 2026-12-22 on Sean's iPhone (iOS 27.3) over USB, Windows, tree of dfcd838: the"
created: 2026-12-22T10:09:02Z
author: device-test-1222
scope:
  - rust/crates/compote/**
about: TASK-3013c9d2f3a5
seq: 5
schema: 4
version: 1
---

 ipa of compote dev build --sign --ipa (clean build, 2m07) was installed unchanged with compote-device install (no re-signing) and compote launch started it (pid 29618), 1 run. Before that, launch was refused ('profile has not been explicitly trusted') for this ipa and for one signed by compote install alike: compote uninstall had removed the team's only app, which drops the developer's trust on iOS; it worked once Sean trusted the developer again in Settings. Killing dev build mid-compile leaves module cache locks on which the next build waits without end (0 CPU): deleting compote/.compote-tmp clears it.
