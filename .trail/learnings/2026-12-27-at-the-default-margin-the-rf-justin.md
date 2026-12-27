---
title: "At the default margin the RF monitor raises false mic dropouts on a real rack, and retuning is not the cause"
author: Justin
date: 2026-12-27
branch: avantis-live-test-learning
cost: { minutes: 12, tokens: 179444 }
id: l-7bf1732c
scope: repo
status: active
src: agent
touches:
  - native/modules/rf_monitor/src/watch.rs
  - app/static/layout-render.js
  - native/relay-rf/src/main.rs
  - native/relay-rf/tests/hardware.rs
  - native/relay-rf/src/sweep.rs
  - tests/_live.py
  - native/modules/rf_monitor/src/routes.rs
  - native/modules/rf_monitor/src/settings.rs
  - native/modules/rf_monitor/src/service.rs
  - native/modules/rf_monitor/src/reader.rs
---

## Decided
Tested 2026-12-27 for issue 1159 with a real RTL-SDR beside a ten-mic rack. No code was changed. Until the watch is fixed, use a 25 dB margin: 45 s gave 9 false events at 10 dB and none at 25 dB. Mics that were on mostly read 40 to 60 dB over the floor; the bursts reached about 22 dB.
- One reading over the margin is enough to count a mic as heard, so a short burst on a silent mic becomes a dropout. A burst can also clear a real alarm.

## Tried and ruled out
- Stale samples left from the previous tune: the bursts also appear while staying on one frequency, and inside a saved clip, which is one continuous capture. Whether they are in the air or made by the dongle was not settled.

## Watch out
- Four saved clips were checked and none held the moment the carrier went: the samples kept from before the alert cover less time than the dropout delay.
- Auto gain looks only around the first mic, so a strong mic elsewhere can go over its headroom limit.
- A board draws at most six lines, so a longer roster loses mics without saying so.
- Not tested: Windows, Linux, unplugging the dongle, a real mic coming back.

In the code: native/modules/rf_monitor/src/watch.rs (Mic::step), reader.rs (RING_BYTES, auto_gain), app/static/layout-render.js (lines.slice(0, 6)); setting margin_db.
