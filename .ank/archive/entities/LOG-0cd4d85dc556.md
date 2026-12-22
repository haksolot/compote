---
id: LOG-0cd4d85dc556
type: log
title: "2/6 Windows, the vendor's driver as it is: no way to send AWDL. Seen on Sean's PC on 2026-12-22"
created: 2026-12-22T15:05:19Z
author: worker-c9c0-airdrop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 9
schema: 4
version: 1
---

 with read-only commands: AX201 PCI 8086:A0F0 subsystem 0074:8086 rev 20, Netwtw10, oem173.inf (netwtw08.inf) 22.130.0.5, WDI driver ("WiFiCx not supported"), firmware 84.72, Network Monitor mode: not supported, IBSS: not supported, Wi-Fi Direct: supported, action frames: supported. Connected on channel 108, which is not an AWDL channel.
- Monitor mode (Npcap's raw 802.11 option, OID_DOT11_CURRENT_OPERATION_MODE): the driver refuses it here. And even where a driver has it, Microsoft's definition is receive only: "The driver cannot send packets either on its own or through a call to its MiniportSendNetBufferLists function" (https://learn.microsoft.com/en-us/previous-versions/windows/hardware/wireless/network-monitor-operation-mode). So it could listen, never answer. Npcap would also be a driver installed beside compote (ADR-4d50).
- Wi-Fi Direct (WinRT): an app sets information elements in Wi-Fi Direct's own advertisement (https://learn.microsoft.com/en-us/uwp/api/windows.devices.wifidirect.wifidirectadvertisement), not a frame, a BSSID or a schedule. AWDL needs vendor action frames at chosen microseconds and data frames on BSSID 00:25:00:ff:94:73.
- Driver OIDs: WDI has a task to send an action frame (https://learn.microsoft.com/en-us/windows-hardware/drivers/network/oid-wdi-task-send-request-action-frame), described for a public action exchange with one peer, waiting for its ACK. It is a message from Windows to the driver; I found no documented way for a program to issue it, and it carries no data frames. Not tried.
- Native Wifi API: WlanIhvControl passes a vendor's private codes; I found no public list of Intel's. Not tried.
Cost, risk and undo of all these: none for the Wi-Fi, since none is usable.
raph559/winawdl reaches the same conclusion for its Realtek card (DESIGN-NOTES.md, "Why the stock driver is out").
