---
id: LOG-bd39c506af35
type: log
title: 1/5 ANSWER (research of 2026-12-24, public sources only; nothing was sent to any device or to
created: 2026-12-24T08:45:00Z
author: worker-6f12
scope:
  - rust/crates/compote-device/**
about: TASK-9edfb912c46f
seq: 1
schema: 4
version: 1
---

 Apple). It looks possible without a Mac, and by a simpler route than CoreDevice: through the paired iPhone, but as a developer install. The iPhone's companion_proxy forwards the watch's own lockdownd (port 62078); we pair with the watch there, and stream the watch app to the watch's com.apple.streaming_zip_conduit. Error 111 belongs to the other route (iPhone's appconduitd, the 'Install' of the Watch app), not to free accounts.
CLOSEST PROOF, same watchOS as ours: a first-generation Watch SE on watchOS 10.6.2, iPhone on iOS 26.6.2, free Personal Team: got 111 from the Watch app, then installed by the USB relay; bundle lookup confirmed and its owner opened the app (2026-11-11). It ran on a Mac, and that watch had been trusted and put in Developer Mode with Xcode. https://github.com/ericlabouve/too-much-trash/blob/fcf403b1a5b8/.agents/skills/iphone-agent/references/watch-deployment.md
WITHOUT A MAC, newer watchOS, free account each time unless said:
- Linux NAS, watchOS 27.0.1: 111 through the iPhone, then the relay installed and opened it (2026-10-25). https://github.com/carcaret/gym-companion-ios/issues/2
- Windows, Ultra 2, watchOS 27.0.1: standalone watch app installed, owner confirms launch. https://github.com/xtool-org/xtool/pull/350
- Ubuntu, Series 7, watchOS 26.6, arm64_32, iPhone iOS 27.2: installed over the iPhone's Wi-Fi tunnel; launch not stated. https://github.com/oacevedo/xtool/pull/1
- Linux, native Swift, InstallComplete 100%, versions not given. https://github.com/xtool-org/xtool/pull/498
- Windows, watchOS 27.2. https://github.com/pookjw/HermesEnabler/issues/54
- Windows, Rust on idevice, Ultra 1, watchOS 26.6, iOS 27.0 (account type not stated). https://github.com/nab138/isideload/pull/22
These are their authors' reports; I reproduced none.
NOT PROVEN BY ANYONE I FOUND, and what the trial must settle: on watchOS 10.6.2, (a) the first pairing from a computer that is not a Mac, (b) revealing Developer Mode through the relay, (c) a Watch4,1. Our iPhone's iOS 27.3 is also newer than every report.
