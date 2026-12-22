---
id: LOG-04d5b7a79dd2
type: log
title: "For the callers (TASK-6e92, TASK-66fc). Each call takes a stream already connected:"
created: 2026-12-22T16:04:52Z
author: worker-7b97-tls
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-7b979f87d90d
seq: 3
schema: 4
version: 1
---

 Sender::discover, send_files, send_links, Receiver::serve(peer, stream, ask), one task per connection. serve returns what came (Files, Links, or Nothing after a mere /Discover) or a TransferError. The limits of the ask's Answer are the caller's to choose from what the user saw. peer is only used to share the places: 4 per peer, 16 in all, the rest is Busy. Several connections can ask at once: showing one question at a time is the caller's work. serve can return up to 2 s after the end, the time to part. send_files takes a closure that writes the archive on a blocking thread: walking a folder, and what to do with symbolic links, is the caller's. No setting for the delays: they are constants in transfer.rs, sender.rs and receiver.rs.
