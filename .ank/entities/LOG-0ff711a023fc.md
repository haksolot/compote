---
id: LOG-0ff711a023fc
type: log
title: compote fetch <app> [directory] now copies the installed .app through the debugger; --kept copies
created: 2026-12-22T14:22:18Z
author: worker-3963-fetch
scope:
  - rust/crates/compote-device/**
  - rust/crates/compote/**
  - docs/**
about: TASK-39635a28d3c8
seq: 8
schema: 4
version: 1
---

 the files of --keep-ipa, --remove-kept removes them; the app_copy example is removed. copyfile.c read at apple-oss-distributions/copyfile main: COPYFILE_RECURSIVE walks the whole tree and, without a status callback as here, stops at the first file it can't copy and returns -1, so frameworks and PlugIns are taken or an error is given. Slow launch: compote looks every 3 s whether the main thread is in _mach_msg2_trap, detaches (packet D) and tries again if not, and copies anyway after 30 s; the symbol is in the macOS SDK's libsystem_kernel.tbd, not checked on iOS, and without it compote copies after 3 s as in the tries. A hung call is interrupted (0x03) after 5 min. AFC gives no permissions, so Mach-O files get the executable bit by their magic. One run on Windows against fake devices: compote-device 145 passed and 2 for its binary, 1 ignored; compote 171 passed, 4 ignored; clippy and fmt exit 0. The function that sets the bit ran on Debian under WSL, outside the crate: 755 for Mach-O, 644 left for the rest. Nothing of this version was tried on an iPhone.
