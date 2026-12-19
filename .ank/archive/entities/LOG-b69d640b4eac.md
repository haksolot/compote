---
id: LOG-b69d640b4eac
type: log
title: "Result, USB syslog of the iPhone during uninstall+reinstall of WatchHost (12:15-12:17): (1) right"
created: 2026-12-19T11:20:42Z
author: claude-2cfa
scope:
  - rust/crates/compote-device/**
about: TASK-2cfa787defb3
seq: 7
schema: 4
version: 1
---

 after the reinstall appconduitd says 'Failed to validate app ... 0xe8008025 (The user did not explicitly trust the provisioning profile)' and 'XTL-3F3S2CJARV.dev.compote.watchhost.watchkitapp: new but untrusted so not installing' (status 5); at 12:16:41 'profileTrustChanged ... now trusted and auto install apps is enabled so installing': the Watch app's automatic install needs no action, only the developer trust on the iPhone. (2) Placeholder transferred (7180 B) and installed on the watch ('Got install done', this is the icon stuck 'installing' that the human saw), then the real app (24919 B, 4.46x) is streamed and the watch answers 'Got error in install done from remote side': IXUserPresentableErrorDomain 1 "Impossible d'installer HelloWatch" <- MIInstallerErrorDomain 111 'The bundle being installed with bundle ID XTL-3F3S2CJARV.dev.compote.watchhost.watchkitapp is authorized by a free provisioning profile, but apps validated by those are not allowed to be installed from this source.' (LegacyErrorString ApplicationVerificationFailed, -[MIInstallableBundle _validateBundle:...allowingFreeProfileValidation:...]). Signing, entitlements, arm64_32 slice and minos 10.0 pass; watchOS 10.6.2 refuses free-profile apps that come through appconduit (the iPhone companion path).
