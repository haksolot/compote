---
id: LOG-66cd7089ae2c
type: log
title: USB works, DDI already mounted (personalized). Throwaway hidden subcommand `compote-device --udid
created: 2026-12-19T11:26:05Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-1d2ac30cc990
seq: 1
schema: 4
version: 1
---

 00008130-0010393A366A001C mirror-probe --out usb.hevc --secs 10` (idevice feature display_stream + uuid; flow copied from idevice tools/src/coredevice_stream.rs: DisplayServiceClient::connect_rsd, two jktcp bind_udp(0) ports, startmediastream audio (mode 6) then video (mode 5, displayID 1) on one clientSessionID, clientSupportedFeatures=140). jktcp 0.1.8 already carries UDP over the software tunnel, so no extra transport is needed. Timings: displayservice connect 3 ms, both starts 275 ms, first RTP 595 ms after start. streamConfig: CustomWidth 1184 x CustomHeight 2560 (SPS says 1184x2576 coded, no crop window seen by ffprobe), Framerate 60, TXMaxBitrate/RXMaxBitrate 6000000, TXMinBitrate 333000, RateAdaptationEnabled, KeyFrameInterval 0, PT 100, SRTP 0, HEVC Main yuvj420p. RTCP is muxed on the RTP port (SR from the same source port 54094, RTCPRemotePort = our port). 10 s: 4743 RTP packets, 451 frames (~46.6 fps with content moving), 4.5 Mbit/s. ffmpeg decodes with zero errors; `ffplay -autoexit -f hevc usb.hevc` plays it, exit 0; frame 200 shows the live screen. parse_answer_media_blob returned an empty blob (answer media blob probably zlib'd), irrelevant: streamConfig has everything.
