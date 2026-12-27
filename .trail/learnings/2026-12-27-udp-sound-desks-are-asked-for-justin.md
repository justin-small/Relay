---
title: "UDP sound desks are asked for ten values at a time and unanswered ones again, because an M32 lost replies at full pace"
author: Justin
date: 2026-12-27
branch: work/issues-1211-1214
cost: { minutes: 6, tokens: 76308 }
id: l-c6430248
scope: repo
status: active
replaces: l-a5d76f1d
src: agent
touches:
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/modules/audio_mixers/tests/desks.rs
  - native/modules/audio_mixers/src/bench.rs
  - native/modules/audio_mixers/tests/common/rig.rs
---

## Decided
On 2026-12-27 a live M32C left 97 of 1,352 values unanswered, so channels stayed blank: everything was asked again only until any one name arrived. UDP desks are now asked 10 values every 20 ms instead of 40, and what is unanswered is asked again up to five times. Asking goes on between keepalives, not instead of them.
Rechecked read-only on the live M32C and WING Compact, twice each: every value arrived the first time, so the retry itself is proved only against the fake desk.

## Tried and ruled out
Blaming the test's filter: asking the M32 directly at the old pace lost 25 of 640, at a quarter of it none.
Sending each round in one go: it held up the keepalives, and a desk that went quiet was noticed late.

## Watch out
The Mac was on Wi-Fi; a wired run was not tried.
Forum users say a WING gives OSC updates to one client only, so Relay may cut off another controller. Not confirmed: the request was blocked in the test, so live WING updates are untested.
For live gear, put a filter that passes only read requests between a throwaway Relay and the devices.

In the code: native/modules/audio_mixers/src/drivers.rs (UDP_PACE, ASK_AGAIN, udp_session, everything; Wing::osc_keepalive sends /*S).
