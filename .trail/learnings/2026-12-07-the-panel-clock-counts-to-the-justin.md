---
title: "The panel clock counts to the service time itself and borrows the panel's timer thresholds"
author: Justin
date: 2026-12-07
branch: panel-clock-222
cost: { minutes: 75, tokens: 651089 }
id: l-ea420aad
scope: repo
status: active
src: agent
touches:
  - AGENTS.md
  - firmware/relay-display/README.md
  - firmware/relay-display/build.sh
  - firmware/relay-display/main/CMakeLists.txt
  - firmware/relay-display/main/Kconfig.projbuild
  - firmware/relay-display/main/board_dsi_jd9365.cpp
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/boards/jc8012p4a1c_init.c
  - native/relay-server/tests/clock.rs
  - tests/test_browser.py
---

## Decided
The panels' Clock view (issue 222) counts down to the next start of the schedules picked for the engine, read one
occurrence at a time, with a Planning Center schedule's lead time set to zero. Merged windows would hide a second
service that starts as the first one's window ends, and the lead is when captions start, not when the service does.
The speaker timer's amber and red are the same per-panel values the ProPresenter timers use (default 2:00 and 0:30),
so there is one place to set them. Time passing is not a change; thresholds go over the wire as whole numbers.
When "Sign out signs out" fails, look at the logout response first: it was answered 429. The shared server in the
browser test runs at the request limit, so the last action on it can be refused.

## Tried and ruled out
Thresholds as JSON floats: the panel's integer reader would not read them.
A server test with the audio bus off: the clock feed, like the status feed, starts with the caption engine, so
`/stream` answers 404.
Blaming the branch: it failed run after run on the branch and passed on clean main, but a request count showed the
same load on both (about 2050 against 2045, polling noise) and the same three 429s. Swapping only the admin script
into a clean checkout also passed. The undo in that session was of throwaway scratch checkouts, not of an approach.

## Watch out
The panel's service type is the operator's setting for the panel, not the one named in a Service feed.
In the code: native/relay-server/src/web/clock.rs, firmware/relay-display/main/clock_format.h
The check prints only the page URL, so it reads as a sign-in bug. It can pass and fail with no code change.
In the code: tests/test_browser.py, "Sign out signs out"
