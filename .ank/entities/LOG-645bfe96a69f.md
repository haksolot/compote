---
id: LOG-645bfe96a69f
type: log
title: "Design. src/radio (Linux only): netlink, nl80211, radiotap, cards, record, manager (nmcli), borrow"
created: 2026-12-22T22:44:23Z
author: worker-cd6f
scope:
  - rust/crates/compote-airdrop/**
  - rust/crates/compote/**
  - rust/Cargo.toml
  - rust/Cargo.lock
  - docs/**
about: TASK-cd6f131aaa48
seq: 1
schema: 4
version: 1
---

 (the steps), helper, and Card, a Radio for a caller with no right. The binary compote-awdl is the helper. Order: record written, NetworkManager lets go, Wi-Fi down, ad-hoc cell and monitor made, cell joined on channel 6 once, checked that the Wi-Fi is still down before that. Only the exclusive way: no shared or concurrent one, no hostapd, no other channel. Interfaces are made with NL80211_ATTR_SOCKET_OWNER, so the kernel removes them when the helper dies. The rest is undone by: the helper when its caller dies, the caller when the helper dies, the next start when both did. The record is in /var/lib/compote-awdl, not /run/user, which a logout empties.
