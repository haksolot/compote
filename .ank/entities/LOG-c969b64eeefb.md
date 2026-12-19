---
id: LOG-c969b64eeefb
type: log
title: "Lock button: indigo send_button(0x0C, 0x30) down/200 ms/up from the home screen locked the iPhone:"
created: 2026-12-19T11:55:22Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-ba081af38a9b
seq: 5
schema: 4
version: 1
---

 next frames black for ~2 s (RTP drops to 1 frame/s), then the always-on lock screen, and the stream kept running and carrying the lock screen (notifications included) without any error. Unlocking needs Face ID or the passcode, i.e. a person (the human unlocked it during this test). iOS also posts a 'Device Hub: This device was viewed remotely from Mac' notification for these sessions, and Settings lists the host ('compote ... peut consulter et contrôler cet appareil') with a Unpair button. Wi-Fi (`--wifi hid-probe`): Home, tap (Spotlight pill), typing, Backspace and a horizontal drag (opened the App Library from the last page) all land; latency send -> first changed frame: keys 94-102 ms, tap 149 ms, drag 173 ms, Home 393-502 ms (USB: 52-75 / 116 / 158-168 / 393-413). Keyboard layout: lockdown com.apple.international only gives Language fr-FR / Locale fr_FR and the supported lists, no hardware-keyboard layout key, so mirror-stream can only guess the layout from the locale or require a US hardware layout. Verdict: everything the criterion asks works through idevice 0.1.68 core_device::hid while a display stream is active; for TASK-d536, tap/drag/touch map to UniversalHidServiceClient with pixel*65535/CustomWidth|Height, buttons and keys to IndigoHidClient (home 0x0C/0x40, lock 0x0C/0x30, volume 0xE9/0xEA, siri 0xCF), and {"text"} needs a layout table. Throwaway hid-probe removed before commit.
