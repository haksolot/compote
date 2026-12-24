---
id: LOG-2d05a16abf02
type: log
title: "WRITTEN, not tried on a device: commit 1efe2713, probe removed in c7702bcf."
created: 2026-12-24T10:37:56Z
author: worker-6f12
scope:
  - rust/crates/compote/**
  - rust/crates/compote-device/**
  - docs/**
about: TASK-00bd8a69ab7d
seq: 1
schema: 4
version: 1
---

 compote-device/src/watch_app (relay, record, conduit) and compote/src/device/watch.rs.
PEOPLE SEE: compote dev and compote install put the watch app of a free account on the watch after the iOS app; --trust-watch replaces the question where there is no terminal; compote uninstall <app> --watch; compote watch forget. compote debug leaves the watch out. A failure on the watch keeps the iOS app, says so and exits with 1; compote dev then doesn't launch the iOS app.
FREE OR PAID: by the count Apple gives with the App IDs (10 or fewer: free), the test compote already had. No count: taken for paid, today's way unchanged.
RECORD: devices/<watch UDID>/watch-pairing.plist in the config directory, written like the other pairing records (0600 on Unix, the user's own folder on Windows). It has no Debug, so it can't end up in a message.
QUESTIONS OF THE BRIEF
1. RootPrivateKey in Pair: no longer sent. libimobiledevice removes both private keys before it sends (src/lockdown.c, 'remove stuff that is private'), go-ios sends five fields and no key (ios/pair.go); idevice and pymobiledevice3 send it. Those two speak to iPhones: the trial of 2026-12-24 on the watch sent it, so a pairing without it is still to be seen on a watch.
2. Watch-only app and its iOS container: kept. A standalone install was seen elsewhere on watchOS 27.0.1 (xtool 350), nothing proves it on 10.6.2, and ADR-9b78 asks for the container. The trial that would tell: remove the iOS app and the watch app, then stream the watch .app alone with the probe of commit e3979452, and open it.
3. Window closed: compote now hears it (Windows leaves 5 s, enough when the iPhone answers), and SIGTERM and SIGHUP. For a killed process, the ports are noted in devices/<iPhone UDID>/watch-forwards before they are asked for; the next command that reaches this iPhone on USB, or the watch, stops them. The file is locked while used: one compote at a time on the watch.
4. Opening the app from the computer: no source does it by this way. compote says to open it on the watch.
CHOICES: an InvalidHostID (watch erased, or told to forget) asks again and makes a new identity. The same Pair request goes every 2 s while the prompt is up, 2 min at most; nothing else is sent twice. Over Wi-Fi the code uses the companion proxy of the tunnel compote opens; never tried.
TESTS: 21 run on Windows on a fake iPhone and watch with TLS, and 3 in compote, each seen to fail with its rule broken. A 22nd, the file mode of the record, is for Unix only and never ran. compote refresh does not renew the app on the watch: TASK-2569.
