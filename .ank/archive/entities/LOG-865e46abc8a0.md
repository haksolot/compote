---
id: LOG-865e46abc8a0
type: log
title: "Conclusion: with a free account the path of ADR-bcee (watch app in Watch/, installed through the"
created: 2026-12-19T11:20:44Z
author: claude-2cfa
scope:
  - rust/crates/compote-device/**
about: TASK-2cfa787defb3
seq: 8
schema: 4
version: 1
---

 paired iPhone) cannot work: the iPhone side works end to end (install via compote-device, embedded watch app does not count toward the 3-app limit, automatic transfer without the Watch app), but watchOS installd rejects free-profile apps from the companion source (MIInstallerErrorDomain 111). WKWatchOnly in a stub container was not tried: it travels the same appconduit path and is validated by the same free profile, so it would hit the same check. What would be needed instead: (a) a paid Apple Developer Program team, whose development profiles are not 'free' and should pass this check through the iPhone unchanged; or (b) installing straight onto the watch the way Xcode does for free teams, over CoreDevice: the watch in Developer Mode, paired over the network with RemotePairing (_remotepairing._tcp), then the installation/CoreDevice services through an RSD tunnel to the watch itself (idevice has RemotePairing and RSD pieces already used for the iPhone over Wi-Fi). (b) contradicts ADR-bcee's 'installs it only through the paired iPhone' and needs a new decision. Also for compote's signer: register the watch UDID (class APPLE_WATCH accepted with platform IOS), walk Watch/*.app, keep APPLE_WATCH devices in profiles, rewrite WKCompanionAppBundleIdentifier to the XTL- host id. Throwaway tool: $TMPDIR/watchsign/Sources/watchsign/main.swift (not committed). Cleanup: WatchHost (XTL-3F3S2CJARV.dev.compote.watchhost) uninstalled again, which also removes the stuck watch placeholder; Hello.dev is still uninstalled and must be reinstalled with compote dev from its project. App IDs XTL-3F3S2CJARV.dev.compote.watchhost(.watchkitapp) and the watch device stay registered on the team.
