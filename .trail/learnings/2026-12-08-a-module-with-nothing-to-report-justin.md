---
title: "A module with nothing to report must say nothing, not an empty list, or the network map forgets its devices"
author: Justin
date: 2026-12-08
branch: fix/915-audit-bugs
cost: { minutes: 7, tokens: 217976 }
id: l-6dac7598
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/limits.rs
  - native/modules/unifi/src/controller.rs
  - native/relay-server/src/web/ws.rs
  - native/relay-captions/src/session.rs
  - native/relay-captions/src/translate.rs
  - native/relay-server/src/show.rs
  - native/relay-server/src/tally.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/boards_routes.rs
  - native/relay-server/src/network_routes.rs
---

## Decided
Issue 915. For a module that is on, no answer from its gear feed now means "not reporting": the Network page keeps the last device list and marks the source. An answer with an empty list means the devices are really gone.

## Tried and ruled out
Treating a missing devices field as silence: some modules (NDI) answer with channels only and are healthy.

## Watch out
Dante gives no answer until its first scan, so it shows as not answering until then.
In the code: GearFeed in native/relay-core/src/caps.rs; snapshot() in native/relay-server/src/network_routes.rs.
