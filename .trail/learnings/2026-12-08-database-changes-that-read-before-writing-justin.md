---
title: "Database changes that read before writing take the write lock first, and module switching runs one at a time"
author: Justin
date: 2026-12-08
branch: lifecycle-races-913
cost: { minutes: 9, tokens: 222408 }
id: l-82cf14da
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/registry.rs
  - native/relay-server/src/modules_routes.rs
  - native/modules/lighting/src/service.rs
  - native/modules/tally_arbiter/src/service.rs
  - native/modules/tally_arbiter/src/lib.rs
  - native/modules/wireless_mics/src/service.rs
  - native/modules/wireless_mics/src/lib.rs
  - native/modules/lighting/src/tlc.rs
  - native/modules/lighting/src/qlcplus.rs
  - native/modules/propresenter/src/lobby.rs
---

## Decided
- A SQLite transaction that reads and then writes starts with BEGIN IMMEDIATE. A deferred one fails at once with busy, ignoring the busy timeout (issue 913).
- Starting and stopping is serialised: one lock per module in the registry, plus one in each service that restarts itself on a network change.
- The switch route runs in its own task, so a browser that disconnects cannot leave a module half started.

## Watch out
- A module must not switch itself from inside its own start or stop: that waits on the lock it already holds.

In the code: `begin_with("BEGIN IMMEDIATE")`, `Registry::switching`, the `life` mutex in the lighting, tally_arbiter and wireless_mics services.
