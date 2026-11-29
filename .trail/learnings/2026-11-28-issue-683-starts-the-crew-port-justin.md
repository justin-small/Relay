---
title: "Issue 683 starts the Crew port in Rust with the module trait's crew tabs and user pages and a fuller directory, and the module itself follows in later pull req…"
author: Justin
date: 2026-11-28
branch: main
cost: { minutes: 7, tokens: 155797 }
id: l-cdf50310
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/lib.rs
  - native/relay-core/src/module.rs
  - native/relay-server/src/modcaps.rs
  - docs/rust-server.md
---

## Decided
Issue 683 (port Crew to Rust), Justin chose core pieces first: crew tabs, user pages, panel prefixes and geolocation pages joined the Rust module trait with the registry's user_nav, crew_nav, crew_scripts and crew_styles, and the Directory capability gained teams, item and match_name. Crew itself follows in later pull requests: people, devices and check-in, then checklists and resources, then notifications with web push, then chat.

## Tried and ruled out
Assuming core lacked a directory and a device list: the Rust server already has DirectoryStore (modcaps.rs) and trusted devices (relay-auth); only the crew-specific methods were missing. Web push (VAPID and aes128gcm) has no Rust crypto crate in the lockfile yet (aes-gcm and hkdf are there, p256 is not).

## Watch out
Core devices have no Rust for_part yet: crew's Wi-Fi device and push rows need it when they are ported.
In the code: native/relay-core/src/module.rs, registry.rs, caps.rs, native/relay-server/src/modcaps.rs, docs/rust-server.md "Crew tabs and user pages".
