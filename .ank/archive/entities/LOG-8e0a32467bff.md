---
id: LOG-8e0a32467bff
type: log
title: "Format facts. BTPacketLogger messages: a little-endian u16 length, then a PacketLogger record"
created: 2026-12-22T14:39:18Z
author: worker-969b-bluetooth
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-969b7b12f369
seq: 1
schema: 4
version: 1
---

 (big-endian length, seconds, microseconds, kind, payload), as libimobiledevice reads them. idevice's client opens the service but its reader is not used: it returns None both for a note of iOS and for the end, and stops on a message under 13 bytes. LINKTYPE 201: the tcpdump.org page says the direction bit is set for host to controller, but libpcap (pcap-bt-linux.c, bluetooth.h), Wireshark (pcap-common.c) and libimobiledevice use 1 for received; compote does as they do. Apple's profile page is now developer.apple.com/feedback-assistant/profiles-and-logs/?name=bluetooth (the bug-reporting address redirects there); downloading needs a sign-in. That the profile expires comes from the brief: no source found for it or for its delay.
