---
title: "Crew call times fire from a five-second pager in Rust, never late and once per occasion, and a rule on a named schedule stays quiet until core can expand sched…"
author: Justin
date: 2026-11-28
branch: rust-crew-683
cost: { minutes: 1, tokens: 1513 }
id: l-9083d695
scope: repo
status: active
src: agent
touches:
  - native/modules/crew/src/calltimes.rs
---

## Decided
Crew's call times are worked out in Rust by a pager task that looks every five seconds, claims each occasion in crew_calltime_runs before notifying, and never fires late (a one-minute grace). A call time aimed at a named schedule is saved and listed but fires nothing in Rust, because core cannot expand a schedule's windows yet. Notifications are stored with a per-person confirm token made by sqlite randomblob, so no random-number crate was added.

## Tried and ruled out
Sending the push in the same slice: it needs a VAPID signing crate (p256), which is not in the lockfile, so storage and the pager came first.

In the code: native/modules/crew/src/calltimes.rs, notifications.rs, pager.rs.
