---
title: The RF monitor raises false mic dropouts on a real rack; a higher margin makes them rarer but does not stop them
author: Justin
date: 2026-12-27
branch: avantis-live-test-learning
cost: { minutes: 1, tokens: 2493 }
id: l-3e0c4a0d
scope: repo
status: active
replaces: l-7bf1732c
src: agent
touches:
  - native/modules/rf_monitor/src/watch.rs
  - app/static/layout-render.js
---

## Decided
Tested 2026-12-27 for issue 1159 with a real RTL-SDR beside a ten-mic rack. No code was changed.
- Works: a mic switched off raised the alert in 6 s, lit the alert button and saved a clip; switching it on cleared the mic's alarm. Unplugging and replugging the dongle on macOS recovered by itself and was told both ways.
- One reading over the margin is enough to count a mic as heard, so a short burst on a silent mic becomes a dropout. A burst can also clear a real alarm. A 25 dB margin instead of 10 cut false events from 9 to none in 45 s, but about two minutes later Backup, which had no steady carrier, still raised one. The margin is a stopgap; the watch needs more than one reading.

## Tried and ruled out
- Stale samples left from the previous tune: the bursts also appear with no retuning at all, and inside a saved clip, which is one continuous capture. Whether they are in the air or made by the dongle was not settled.

## Watch out
- Five saved clips were checked, one from a mic switched off on purpose, and none held the moment the carrier went: the samples kept from before the alert cover less time than the dropout delay.
- One false dropout keeps the shared alert button lit after the real mic is back.
- Auto gain looks only around the first mic, so a strong mic elsewhere can go over its headroom limit.
- A board draws at most six lines, so a longer roster loses mics without saying so.
- Not tested: Windows, Linux.

In the code: native/modules/rf_monitor/src/watch.rs (Mic::step), reader.rs (RING_BYTES, auto_gain), app/static/layout-render.js (lines.slice(0, 6)); setting margin_db.
