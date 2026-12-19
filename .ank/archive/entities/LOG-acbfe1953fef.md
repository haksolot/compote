---
id: LOG-acbfe1953fef
type: log
title: "Device paused by t1y (w-04c5 check); device-free clauses done test-first, each red then green:"
created: 2026-12-19T12:07:11Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-d53693646cfa
seq: 5
schema: 4
version: 1
---

 input parsing (14 tests), pixel->HID (x*65535/W rounded+clamped; my first literal for (496,934) was wrong, 27453.85 rounds to 27454, the red caught it), SPS picture size (Exp-Golomb parser with emulation-prevention removal, fixture = the real iPhone SPS -> 1184x2576), displayed geometry (coded cropped to negotiated 1184x2560, turned when landscape), events (Announcer: started once on the first keyframe, geometry on change; stopped; input-error), keyboard layouts us and fr (Apple French AZERTY ISO: letters a/q z/w m, digit row & é " ' ( § è ! ç à with Shift for digits, ) - $ ù , ; : = keys; dead keys and Option characters unsupported -> input-error). The fr table's digit-row/bottom-row choice (Mac rather than Windows AZERTY: ! on the 8 key, § on 6, = on the US / key) is UNVERIFIED until the device is back. Lock safety (t1y's rule): lockdown has no lock-state key; devicectl's 'device info lockState' and pymobiledevice3's get_lockstate use the CoreDevice service com.apple.coredevice.deviceinfo, feature com.apple.coredevice.feature.getlockstate (passcodeRequired, unlockedSinceBoot). idevice 0.1.68 has no wrapper but CoreDeviceServiceClient is public, so mirror-stream will query it before every text/key line and refuse with reason 'device locked' when passcodeRequired is true, or 'device lock state unknown' if the query fails (fail closed). Service availability on iOS 27.3 and the field names are UNVERIFIED (from memory of devicectl/pymobiledevice3) until the device is back.
