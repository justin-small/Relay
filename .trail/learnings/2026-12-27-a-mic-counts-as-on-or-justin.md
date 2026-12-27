---
title: "A mic counts as on or back only after three strong readings in a row, and a clip is held from the moment the mic goes quiet"
author: Justin
date: 2026-12-27
branch: fix/rf-false-dropouts
cost: { minutes: 1, tokens: 4692 }
id: l-d832e7dc
scope: repo
status: active
replaces: l-3e0c4a0d
src: agent
touches:
  - native/modules/rf_monitor/src/watch.rs
---

## Decided
2026-12-27, issue 1159, on a real RTL-SDR beside a ten-mic rack. Short bursts of noise, 20 dB and more over the floor, hit mics that are off.
- One strong reading used to count a mic as heard, so a burst became a dropout, and could clear a real one. It now takes three new readings in a row.
- A carrier that shows in more than one reading in five is weak, not gone, so it is no dropout. Lone bursts do not restart the clock.
- The samples for a clip are held when the mic goes quiet, since the alarm comes seconds later. A real mic switched off gave a clip with the cutout in it.
- At the default margin: 9 false events in 45 s before, none in 60 s after.

## Tried and ruled out
- A higher margin alone: at 25 dB a false alarm still came.
- Three readings in a row without the one-in-five rule: a weak mic hovering at the margin raised alarms.
- Stale samples from the previous tune as the cause: the bursts also appear with no retuning.

## Watch out
- Any single reading can be a burst, so nothing should decide on one.

In the code: native/modules/rf_monitor/src/watch.rs (SURE_READINGS, since_quiet), reader.rs (Cmd::Hold, RING_BYTES), service.rs (tick).
