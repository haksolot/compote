---
id: LOG-13a9a5d32bed
type: log
title: "Not checked against a real AirDrop, all of it. Least sure: the /Upload goes in chunks with no"
created: 2026-12-22T16:04:47Z
author: worker-7b97-tls
scope:
  - rust/crates/compote-airdrop/**
  - rust/Cargo.toml
  - rust/Cargo.lock
about: TASK-7b979f87d90d
seq: 2
schema: 4
version: 1
---

 Content-Length (owly's spec says Apple senders use both, owly itself sends a length); senders are not asked for a TLS certificate, where owly asks for an optional one (an Apple certificate names the owner's account, and compote has no use for it); no SNI is sent; the bundle id is com.apple.finder; the certificate is P-256 with the name AirDrop; a receiver gives its user 30 s, where owly's spec advises 15 s and says senders wait about 45 s; a sender waits 60 s.
