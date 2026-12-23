---
id: LOG-eb219d4464ab
type: log
title: "Cause, by reading: compote sends 'timeout': 3600 in both startmediastream calls (vendored idevice,"
created: 2026-12-23T00:41:00Z
author: worker-b590
scope:
  - rust/crates/compote-device/**
about: TASK-b59061530879
seq: 1
schema: 4
version: 1
---

 display_stream/client.rs, build_start_parameters, hard-coded, never exposed). The device's answer says RTCPTimeoutInterval=3600, the same number: that the one sets the other is an inference until the iPhone answers another value to another timeout. The other fields sent (receiverIP/Port, senderIP/Port, type, direction, clientSupportedFeatures, options: transport, access network, session id, display; the offer: call id, media blob, mode, endpoint info) name no timeout. RTPTimeoutEnabled=false is the device's, no field known for it.
