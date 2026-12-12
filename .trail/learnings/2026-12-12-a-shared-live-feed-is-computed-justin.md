---
title: "A shared live feed is computed once per feed, but a new reader still gets a freshly made first frame when the message says what time it is"
author: Justin
date: 2026-12-12
branch: claude/911-feed-fanout
cost: { minutes: 9, tokens: 351570 }
id: l-f6b75248
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/fanout.rs
  - native/relay-core/src/lib.rs
  - native/relay-show/src/tally.rs
  - native/relay-server/src/tally.rs
  - native/relay-server/src/web/streams.rs
  - native/relay-server/src/web/clock.rs
  - native/relay-server/src/app.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/src/routes.rs
  - native/modules/intercom/src/presence.rs
---

## Decided
Issue 911: one producer per feed publishes to all readers and stops when the last leaves. Feeds whose messages carry the time (status, clock, tally, signage, rundown) make each new reader its own first frame, then follow the shared ones and skip a duplicate. Intercom's snapshot and the single-camera tally have no time in them, so they replay the latest.

In the code: relay_core::fanout (Fanout, Framed, Sent).

## Tried and ruled out
Replaying the cached frame to every new reader, as the issue suggests: panels and signage players set their clocks from server_time, so a frame up to a tick old (or minutes, for signage, which only publishes on change) would skew them.

## Watch out
A new live feed with a time field must follow the own-first-frame pattern.
