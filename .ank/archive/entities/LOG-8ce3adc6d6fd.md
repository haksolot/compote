---
id: LOG-8ce3adc6d6fd
type: log
title: 4/6 Windows, the other ways.
created: 2026-12-22T15:05:28Z
author: worker-c9c0-airdrop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 11
schema: 4
version: 1
---


- The card given to a Linux in a VM: no. Hyper-V's device assignment is not supported on Windows 10 or 11 (https://learn.microsoft.com/en-us/troubleshoot/windows-server/virtualization/troubleshoot-hyper-v-gpu-assignment-partitioning-passthrough-issues), and WSL 2 takes USB devices through usbipd-win, not PCI ones (https://learn.microsoft.com/en-us/windows/wsl/connect-usb). The AX201 is PCI, half in the chipset. Starting the PC on a Linux USB stick does work in principle: that is the Linux way, and Windows is not running.
- Another radio of the machine: the built-in Bluetooth (Intel, USB 8087:0026) sends the BLE wake-up but cannot carry AirDrop, whose data goes over AWDL. This PC has no second Wi-Fi card.
- A USB adapter driven by compote (set aside by Sean, kept for the criterion). WinUSB binding with a self-made or bought certificate, administrator once; the built-in Wi-Fi is untouched; no DMA into the PC's memory, so a crash costs the adapter only; unplugging undoes it. The MT7612U is the one with the best notes: owly has it both ways with iPhones on Linux (channel 149, 38 MB in 37 s), and HowlDrop (https://github.com/t4t5/owly/issues/72) runs one from Windows through WSL 2 and usbipd. Linux's mt76 driver is BSD-3-Clause-Clear (headers read), so portable to MIT compote; its firmware licence was not read. On Linux the kernel drives it. This is the safest Windows way, by far, and costs an adapter.
