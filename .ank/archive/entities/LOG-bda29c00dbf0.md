---
id: LOG-bda29c00dbf0
type: log
title: "Dead end: lockdown over TCP (port 62078, usbmuxd pairing record) answers GetValue (info works) but"
created: 2026-12-18T20:57:54Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
about: TASK-4fe6863e9a1d
seq: 2
schema: 4
version: 1
---

 the device closes the TLS connection for every service tried over Wi-Fi: mobile_image_mounter (at QueryPersonalizationIdentifiers), CoreDeviceProxy (so no tunnel), crashreportmover. ddi-status over Wi-Fi reports 'not mounted' falsely. So legacy lockdown-over-Wi-Fi is not a route on iOS 27.
