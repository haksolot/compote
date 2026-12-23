---
id: LOG-f35a1fdfe2b8
type: log
title: "3/8 MEMORY, a dead host. nekodrop issue 346 (https://github.com/zheznanohana/nekodrop/issues/346):"
created: 2026-12-23T00:19:47Z
author: worker-plan
scope:
  - rust/crates/compote-airdrop/**
about: TASK-083376088657
seq: 3
schema: 4
version: 1
---

 Apple's AppleUsbFilter.dll failed a check and took down the shared host; the card's proxy died with it; within 3 s other programs crashed on code of combase.dll overwritten by bytes that look like an Intel received-frame header. The reporter calls the DMA cause a deduction. Fix: a host of its own (UmdfHostProcessSharing=ProcessSharingDisabled). Left open, by the author's own words: if the proxy is not back in 10 s, the card's DMA cannot be stopped. winawdl lists the same hole, and sleep with the radio on.
SEEN ON THIS PC: the same kind of failure happens here. Among the events 10116 ("offline because of a user-mode driver failure") kept in the system log, the Apple mobile device driver appears 4 times on 20 and 21 December, in a shared host. The cause of each was not looked for.
What stops the card for certain, once the host is dead?
- Microsoft's page on a failed UMDF driver says the reflector ends the I/O, the kernel stack is unloaded and the device restarted or disabled (https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/how-umdf-handles-driver-failures). It says nothing of bus mastering or DMA. I found no page where Microsoft promises that Windows turns bus mastering off then. Not known.
- Function-level and platform-level resets: Intel's driver declares both here (netsh wlan show wirelesscapabilities, seen). They are asked for through a kernel interface (https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/working-with-guid-device-reset-interface-standard); I found none for UMDF. D3cold or a PnP disable: no promise found, and both would come after the death.
- So with UMDF alone the pages are freed by one event and the card is stopped by another, and I found nothing that orders them. A watcher shortens the gap and cannot close it.
CONCLUSION: the UMDF way of ADR-2653 is not acceptable on a PC in use. Only a design where the memory outlives the driver's host until the card is reset, or where the IOMMU fences the card, is.
