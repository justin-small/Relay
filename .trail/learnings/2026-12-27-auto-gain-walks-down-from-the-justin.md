---
title: "Auto gain walks down from the top and trusts a gain only after five clean readings on every mic's tune"
author: Justin
date: 2026-12-27
branch: fix/rf-monitor-leftovers
cost: { minutes: 11, tokens: 188753 }
id: l-b4af6655
scope: repo
status: active
src: agent
touches:
  - native/modules/rf_monitor/src/reader.rs
  - native/modules/rf_monitor/src/service.rs
  - app/static/layout-render.js
  - native/modules/rf_monitor/tests/service.rs
  - tests/js/layout_lines.test.mjs
  - tests/js/signage_board_widgets.mjs
  - native/modules/rf_monitor/src/widgets.rs
---

## Decided
2026-12-27, on a real RTL-SDR with a transmitter close by. Auto gain starts at the highest step and only ever goes down, one tune after another. Each tune must read clean five times in a row. Ten runs gave 25.4 to 29.7 dB, with the strong mic about 12 dB or more under full scale.

## Tried and ruled out
- Walking up through every gain on every tune: it took 15 s for ten mics and would pass a minute for a long, spread out roster. It also once stopped at 43.4 dB, where the strong mic was close to full scale.
- Walking down on one clean reading per tune: it once kept the top gain with the strong mic overloading.

## Watch out
- Why a single reading sometimes misses a strong carrier was not found.

In the code: auto_gain and GAIN_READINGS in native/modules/rf_monitor/src/reader.rs.
