---
id: LOG-25b69a703fba
type: log
title: 3/6 Windows, a driver of compote's own. (Web and source comments only; nothing installed.)
created: 2026-12-22T15:05:23Z
author: worker-c9c0-airdrop
scope:
  - rust/crates/**
  - docs/**
about: TASK-c9c090bf73db
seq: 10
schema: 4
version: 1
---


A) UMDF register proxy plus a radio in a user process, as nekodrop (GPL-2.0) and winawdl (MIT, its radio/ GPL-2.0 and awdl/ GPL-3.0) do.
How: a UMDF 2 driver takes the card from Intel's, maps its registers and relays them; an elevated process locks physical memory (AllocateUserPhysicalPages2, SeLockMemoryPrivilege), gives the card those addresses, loads the firmware and runs the radio. No kernel code of its own.
Works? nekodrop's author claims both ways on an AX201 43F0; independent users confirm the AX201 family: issue 43 is this PC's ID, A0F0, on Windows build 26300 (one upload in 101 s, the next stalled; an iPad took the same file in 2.7 s), issue 231 (iPhone 13 fine, iPhone Air with the N1 chip never answers). Subsystem 0074 on A0F0: no report found. This corrects the first pass, which found no independent confirmation.
Signature: Microsoft says user-mode drivers need not be signed by Microsoft (https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation). Both projects make a certificate on the PC, put it in the machine's trusted roots and trusted publishers, sign, delete the key. winawdl records it starting with Secure Boot on. No fee; price: administrator, and a new trusted root on the user's machine.
Normal Wi-Fi: gone while the driver holds the card. "On demand" takes it for a transfer only; "Concurrent" makes compote the Wi-Fi client too (scan, WPA, DHCP through a TAP), and Windows' Wi-Fi icon goes: a second product.
Undo: bind Intel's driver again, remove the package and the certificate. When it fails: issue 620 (MT7922, open) and 284 (MT7922): only a full power cut brought the card back; 598 (MT7922): Code 10, Bluetooth gone too; 526 (Intel 9462): Wi-Fi absent until a reboot after a crash on wake.
Worst: issue 346, Intel, Windows 10. The process hosting the driver died, taken down by Apple's USB filter driver (AppleUsbFilter.dll, iPhone plugged in), and the reporter's dumps show received Wi-Fi frames written over the code of combase.dll; the PC's programs crashed until a reboot. The cause (the card's DMA still running into freed memory) is the reporter's inference, and the maintainer agreed. The fix gives the driver a host of its own; the maintainer says a gap remains if the host does not come back in 10 s. This matters to compote: its users have an iPhone plugged in and Apple's driver installed. UMDF offers register and interrupt access, not DMA, so nothing in Windows stops the card for us.
B) WiFiCx kernel driver. Keeps Windows' Wi-Fi list, and does DMA properly. Kernel code must be signed through Microsoft's portal, which needs an EV certificate (sellers list about 290 to 360 dollars a year, ssl.com and ssldragon.com) and an account; attestation is said to be for testing, HLK/WHCP for release. compote would write a whole Wi-Fi driver, and a bug is a blue screen. nekodrop has one, marked shelved and never loaded on hardware (docs/KERNEL.md, docs/HOW-IT-WORKS.md). Test signing instead means Secure Boot off and test mode: not to be asked of users.
Firmware, A and B: Intel's licence (LICENCE.iwlwifi_firmware, copy at https://github.com/wkennington/linux-firmware) allows redistributing the unmodified binary with its notice, but grants patents only for the firmware alone or with an operating system under an open source licence. Windows is not one. A question for Sean, not for me.
Clean sources: OpenBSD's if_iwx.c is ISC, based on the BSD-licensed parts of iwlwifi, and iwlwifi's mvm code is "GPL-2.0 OR BSD-3-Clause" (headers read): compote may port those with their notices. itlwm and nekodrop's iwxradio are GPL-2.0: read only.
ADRs: ADR-4d50's rule is met (the driver is carried in compote, the firmware can be pinned), and it accepts a one-time WinUSB binding; but its text also says to use what the system owns "rather than fighting it", and this replaces it. ADR-3c99 allows the firmware as a pinned, hashed download listed in docs/how-it-works.md.
Read on this PC: registry UEFISecureBootEnabled = 0, so Secure Boot looks off (Confirm-SecureBootUEFI was refused without administrator); virtualization-based security running, memory integrity not; Smart App Control off.
