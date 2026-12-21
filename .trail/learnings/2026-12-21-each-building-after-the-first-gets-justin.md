---
title: "Each building after the first gets its own captions engine; the first keeps the old settings, routes and viewer link"
author: Justin
date: 2026-12-21
branch: captions-per-building
cost: { minutes: 46, tokens: 666224 }
id: l-e9d001c0
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/campus.rs
  - native/relay-server/src/scheduler.rs
  - native/relay-core/src/caps.rs
  - native/modules/planning_center/src/lib.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/lib.rs
  - native/relay-server/src/web/streams.rs
  - native/relay-server/src/tagacts.rs
  - native/relay-server/src/app.rs
---

## Decided
Issue 1025: the oldest building stays exactly what one-building Relay was, so printed QR codes, schedules, modules and recordings do not move and upgrades need no migration. Every other building gets its own engine, hub, recorder and scheduler reading `building_captions.<building ref>`. Languages are off until ticked there and an unset audio lane refuses to start, so nothing is billed or captioned by inheritance. Only the first building tells modules the stream started or stopped, so OBS and REAPER follow it alone.
In the code: `campus.rs`, `campus_routes.rs`, `?building=` on the caption routes.

Offline captions measured on relay-win (Xeon W-2135, WSL, TDT-CTC 110M, 13 s clip): 0.68 s alone, 0.84 s with two engines, 0.97 s with three, about 336 MB each, under the 1.5 s partial interval. Speaker labels, larger models and real Windows were not measured.

## Tried and ruled out
One engine switching between buildings: they have to caption at the same time.

## Watch out
A cue still only starts captions just before a window, in every building. The parallel test run on a busy Mac can fail `test_mock_devices_live.py` on a port already in use; it passes alone.
