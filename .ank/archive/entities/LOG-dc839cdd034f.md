---
id: LOG-dc839cdd034f
type: log
title: 4/5 THROUGH THE IPHONE, LIMITS (questions 5 and 6).
created: 2026-12-24T08:45:11Z
author: worker-6f12
scope:
  - rust/crates/compote-device/**
about: TASK-9edfb912c46f
seq: 4
schema: 4
version: 1
---


Over USB: yes, that is the relay of 1/5. Over the iPhone's Wi-Fi: companion_proxy drops plain Wi-Fi lockdown, but works in the RSD tunnel compote-device already opens (oacevedo/xtool pull 1). RemotePairing through the iPhone: nothing found that does it, and it isn't needed.
Rules seen in the sources, for the code:
- companion_proxy answers one command per connection (ours does too, watches.rs), and Apparition and WatchLoader say a forward lives as long as the connection that asked for it: keep that connection open. isideload closes it and still works, so this is not settled.
- Each watch service gets its own forward, with TLS from the watch's pairing record when lockdown says so. The forwarded port can take a second to accept.
- The forward has no 'which watch' parameter: refuse when more than one is paired, and check UniqueDeviceID before pairing.
- isideload pairs with the watch using the iPhone record's HostID; Apparition uses an identity of its own. Take the second: a record for the watch alone, never the iPhone's.
- Install can fail while the install coordinator is busy (IXErrorDomain 48); isideload and AltStore's proposal (https://github.com/altstoreio/AltStore/issues/1912) retry.
- Watch unlocked, near the iPhone. On 10.6.2 the success was with the iPhone's Bluetooth off and the watch on Wi-Fi; whether that is needed is unknown.
- arm64_32 is right for a Watch4,1; the Ultra 2 on watchOS 27 refused it.
Free account: the watch app takes one App ID (10 per 7 days), the profile lasts 7 days. A standalone watch app was installed with no iPhone app beside it (xtool 350, watchOS 27.0.1), so the stub container may not be needed on this route: one App ID instead of two, and no slot of the three on the iPhone. Unproven on 10.6.2.
App IDs used by this research: 0.
