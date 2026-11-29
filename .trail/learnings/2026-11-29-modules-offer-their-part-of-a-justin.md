---
title: "Modules offer their part of a phone to core by providing a named capability, and core's phones list reads them all"
author: Justin
date: 2026-11-29
branch: crew-plan-times-683
cost: { minutes: 4, tokens: 36793 }
id: l-3df31820
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/modules/crew/src/lib.rs
  - native/modules/crew/src/notifications.rs
  - native/modules/crew/tests/routes.rs
  - native/relay-core/src/caps.rs
---

## Decided
A module's part of a phone is provided as `devices.part.<kind>` holding a `DevicePart` (label, table, async `describe`). Core's phones list will read every part with `using_all("devices.part.")`. Crew provides `crew_checkin` and `crew_push`; providing in `start` and withdrawing in `stop` keeps them off while the module is off.

## Tried and ruled out
Building `/api/admin/phones` in Rust in the same change: it is a core feature (rename, forget, merge) of its own, not part of the Crew port.

## Watch out
Nothing displays the parts yet; the Rust server has no phones route.
In the code: native/relay-core/src/caps.rs (`DevicePart`), native/modules/crew/src/lib.rs (`start`).
