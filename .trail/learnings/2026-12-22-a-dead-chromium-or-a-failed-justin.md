---
title: "A dead Chromium or a failed NDI output is an error that gets retried, never a frozen picture reported as sending"
author: Justin
date: 2026-12-22
branch: main
cost: { minutes: 25, tokens: 648370 }
id: l-2de36219
scope: repo
status: active
src: agent
touches:
  - native/modules/reaper/src/machine.rs
  - native/modules/reaper/src/client.rs
  - native/modules/reaper/src/lib.rs
  - native/modules/reaper/src/service.rs
  - native/relay-core/src/schedules.rs
  - native/relay-server/src/screens_routes.rs
  - native/relay-server/src/boards_routes.rs
  - native/modules/signage/src/store.rs
  - native/modules/ndi/src/service.rs
  - native/relay-core/src/caps.rs
---

## Decided
Page outputs and test sources that fail are tried again with a doubling wait, and the module's health warns while one is down (issues 1056-1059). Before, a failed output stayed off until someone toggled it.

## Tried and ruled out
Relying on the DevTools event channel closing when the browser dies: the connection object holds a sender, so the channel never closes and the last frame was resent for ever. A marker event plus a flag is used instead. Failing calls already waiting was also not enough: a call made after the reader ended sat out the whole call timeout, which showed only as a test timing out under the full parallel run.

## Watch out
The combined NDI output is now created before its sources are on the network and sends black until they appear. That and the error-page detection were tested on this Mac, not against real hardware. The REAPER record-state fix has not been tried on a real REAPER.
In the code: native/modules/ndi/src/render.rs (Cdp, GONE), outputs.rs (RETRY_AFTER, retry_due), relay-ndi sink.rs (Combiner::open).
