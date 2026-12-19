---
id: LOG-0778cff3f0a5
type: log
title: HID works during an active display stream (USB, DDI mounted, iOS 27.3). Throwaway hidden subcommand
created: 2026-12-19T11:44:47Z
author: claude-1d2a
scope:
  - rust/crates/compote-device/**
about: TASK-ba081af38a9b
seq: 2
schema: 4
version: 1
---

 `compote-device --udid 00008130-0010393A366A001C hid-probe --out s.hevc --secs 1800`: starts the displayservice stream exactly as in TASK-1d2a (audio then video, one session), records it (Annex B + per-frame arrival time and byte offset), waits 300 ms, connects com.apple.coredevice.hid.universalhidservice (touch) and com.apple.coredevice.hid.indigo (buttons, keyboard), then reads commands from stdin (fed through a FIFO). Effects checked on the recorded frames, no human needed. Surfaces listed: [257] CoreDevice touchscreen (13/4), [512] keyboard, [1026] mainScreenButtons (11/1), [1280] avpCustom, [1281] touchscreenGesture. Observed: (1) indigo send_button(0x0C, 0x40) down/80 ms/up = Home: X app -> home screen. (2) UniversalHidServiceClient::tap on the Kickstarter icon opened Kickstarter; on the X icon (right column) opened X; on the Spotlight pill opened search. (3) drag(x1,y1,x2,y2, 30 steps, 20 ms) vertical scrolled the Kickstarter list and the X video feed; horizontal on the home screen changed page and back. (4) send_keyboard typed into the Spotlight field; Backspace (0x2A) deletes.
