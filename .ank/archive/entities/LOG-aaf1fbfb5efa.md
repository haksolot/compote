---
id: LOG-aaf1fbfb5efa
type: log
title: "5/6 Linux, the built-in card through the kernel's own driver. Source: owly (MIT,"
created: 2026-12-22T15:05:31Z
author: worker-c9c0-airdrop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 12
schema: 4
version: 1
---

 https://github.com/t4t5/owly), its README, crates/owly-radio/drivers.toml and issues; authors' and users' reports, not tried here.
How: nl80211 adds a monitor interface; frames go in and out of it by a packet socket with radiotap headers. Something must ACK the iPhone's frames: the station itself (shared), an ad-hoc cell or hidden AP in its place (exclusive), or a P2P group owner on channel 6 beside it (concurrent). No firmware or driver to ship.
Wi-Fi kept (shared, access point on 6, 44 or 149): MediaTek MT7925; Realtek RTL8851BE, 8852AE, 8852BE, 8852CE; Atheros AR9287.
Wi-Fi down meanwhile (exclusive): Intel 9260, 9560, AX200, AX201, AX210, AX211, BE200; Realtek 8822BE, 8922AE.
Wi-Fi kept on Intel (concurrent, channel 6): AX211 51F0; user reports for AX201 51F0 (issue 163) and AX210 (issue 161, tried with a Mac, the radio stopped once).
Fails: Qualcomm WCN6855 and WCN7850, Intel 7265, 3168, 8260, 8265, MediaTek MT7927; MT7921/7922 unreliable.
The AX201 of this PC, A0F0: works both ways for two users (issues 26 and 73, the latter after an update of owly). Slow on channel 6: 2.4 MB in 10 to 17 s.
Panics: issue 123 (open). An AX201 51F1 panics about 1 start in 4 on kernel 7.3.4, not on the LTS kernel; a second user's A0F0 froze on 7.2.15, with iwd and wpa_supplicant both running, no trace saved. The maintainer has not found the cause. I found no kernel fix. Issue 175: on an A0F0, switching bands about 10 times a second while connected on 2.4 GHz locked the card until a cold power-off; that used a patched driver, but it means compote must not hop bands on this family.
Undo: delete the interfaces, let NetworkManager reconnect; a journal on disk undoes what a crash left. A freeze is undone by a reboot.
Rights: CAP_NET_ADMIN (interfaces, channel) and CAP_NET_RAW (packet socket), says owly-radio's README. Without root for the user: a small helper holding only those two, set up once by compote with the user's password (file capabilities, or a systemd service reached over D-Bus with a polkit rule, as owly does). ADR-4d50 accepts such a one-time step. The AirDrop part runs as the user. hostapd is needed only on cards with no ad-hoc mode: it would be a program beside compote, so those cards are left out at first.
Regulatory: with the domain at 00, 5 GHz is closed to transmission; Intel cards forget the country when the station goes down, hence channel 6.
