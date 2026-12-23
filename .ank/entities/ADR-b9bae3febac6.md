---
id: ADR-b9bae3febac6
type: adr
slug: on-windows-no-radio-on-the-built-in-card-unless
title: On Windows, no radio on the built-in card unless the card cannot write outside its own memory
created: 2026-12-23T00:20:41Z
author: worker-plan
status: accepted
scope:
  - rust/crates/compote-airdrop/**
  - docs/**
constraint: |
  On Windows, compote loads no firmware on the built-in Wi-Fi card and lets it do no DMA unless three things hold: the card is fenced by the IOMMU, or its memory is held by the kernel until the card is reset, and never belongs to a user process; Intel has said in writing that its firmware may be used there, and compote never takes the copy inside Intel's Windows driver; and a spare computer, with an iPhone plugged in, has shown that killing any process during a transfer leaves memory untouched and the Wi-Fi back.
amends: [ADR-26538353b36b]
ratified: a137b93a43ae
anchor: d3fabadae7f445a2a198f5b79193902aeada5e21
verified:
  - by: seanl@sean-laptop
    at: 2026-12-23T00:25:05Z
schema: 4
version: 2
---

## Context

Sean asked on 2026-12-23 for the Windows radio first, with the built-in card, "in a safe way". The findings, their sources, and what is only a guess are in the log of TASK-083376088657, entries 1/8 to 8/8. They were read, or seen with read-only commands; nothing was tried.

ADR-26538353b36b chose a user-mode (UMDF) driver for Windows. Two things found since stand against it:

- **Memory.** Windows gives such a driver no DMA. The projects that do it hand the card the real addresses of a process's memory. When the driver's host dies, that memory goes back to Windows and nothing is known to stop the card first. A user of nekodrop saw his programs overwritten, after Apple's USB driver brought the host down with an iPhone plugged in. On Sean's PC the host of Apple's driver failed 4 times on 20 and 21 December. A host of its own and a watcher make the accident rarer, not impossible.
- **Licence.** Intel's firmware may be copied and used unmodified, but its patents are licensed only for the firmware alone or with an open source system. Windows is not one. The copy inside Intel's Windows driver is under stricter terms and is not for compote.

## Decision

What changes in ADR-26538353b36b is its Windows part only:

- The UMDF driver may take the card and give it back. It may not be the radio.
- A radio on Windows needs a card that cannot write outside its own memory, whatever dies. Two designs could do it: the card given to a small virtual machine through Windows Hypervisor Platform, or a kernel driver that holds the memory until the card is reset. Neither is known to work with this card; the first is probably closed on Windows Home.
- It also needs Intel's written word on the firmware.
- It is shown on a spare PC before it runs on one that somebody works on.

The rest stands: one stack, Linux first, explicit command, bounded time, listed cards, the card given back.

## Consequences

- compote has no AirDrop on Windows with the built-in card for now, and says so.
- The next step is this same laptop started from a Linux USB stick, with Windows' disk not mounted (entry 6/8).
- TASK-b1df stays possible, on a spare PC. TASK-2d76 waits for Intel's answer and for a design that meets this rule; its criterion will need rewriting.

## Alternatives

- Keep ADR-26538353b36b as it is and accept the gap: the accident is rare and a restart ends it, but it can damage unsaved work, and perhaps files, of people who have an iPhone plugged in, compote's own users.
- Drop Windows AirDrop for good: the simplest. This proposal leaves the door open at no cost.
- A USB adapter driven by compote: no DMA from the adapter, the built-in Wi-Fi untouched. The safest way on Windows; Sean set it aside, and only he can bring it back.
