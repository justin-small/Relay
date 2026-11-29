---
title: "Crew call times on a named schedule include the plan's service-time windows, and the phones list waits for a core devices registry"
author: Justin
date: 2026-11-29
branch: crew-plan-times-683
cost: { minutes: 6, tokens: 81868 }
id: l-50a8cead
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/modules/crew/src/calltimes.rs
  - native/modules/crew/src/pager.rs
  - native/modules/crew/src/routes.rs
  - native/modules/crew/tests/routes.rs
---

## Decided
A named schedule that adds the plan's service times is expanded for call times from the `plan` capability's `times`, each window opening `plan_before` minutes ahead of the service. Without Planning Center only the schedule's own windows count.

## Tried and ruled out
Showing Crew's parts on core's phones list: Rust core has no devices registry (Python's `core_devices.register` has no counterpart), so it needs a core design first, not a Crew change.

## Watch out
The plan times are an optional argument threaded through `occasions_on`, `run` and `next_for`; a new caller must pass them or plan windows silently go quiet.
In the code: native/modules/crew/src/calltimes.rs (`schedule_occasions`, `PlanTimes`), pager.rs, routes.rs.
