---
title: "Core's phones list is built in Rust but served only behind RELAY_RUST_PHONES, because a Python module's part cannot be described from there"
author: Justin
date: 2026-11-29
branch: crew-plan-times-683
cost: { minutes: 5, tokens: 70482 }
id: l-5951e2b4
scope: repo
status: active
replaces: l-3df31820
src: agent
touches:
  - native/relay-auth/src/devices.rs
  - native/relay-server/src/app.rs
---

## Decided
Phones (list, rename, merge, forget, and each person's own) are in the Rust server, reading every module's `devices.part.<kind>` plus core's own sign-in and password-session parts. They are mounted only when `RELAY_RUST_PHONES` is set.

## Tried and ruled out
Mounting them always: the intercom still holds its part in Python, so the Rust list would silently omit it.

## Watch out
Forgetting a phone does not call a module's revoke: `DevicePart` has no revoke hook (Crew's are no-ops). A module with a live side to end needs one added before the gate is dropped.
In the code: native/relay-server/src/accounts/phones.rs, native/relay-auth/src/devices.rs, native/relay-server/src/app.rs.
