---
title: "The stage timer's heartbeat is sent only to a follower that asks, and signage keeps no per-screen failure history"
author: Justin
date: 2026-12-26
branch: work/displays-1222-1234
cost: { minutes: 13, tokens: 181383 }
id: l-0a74ba9a
scope: repo
status: active
src: agent
touches:
  - native/modules/stage_timer/src/stream.rs
  - app/modules/stage_timer/static/screen.js
  - app/modules/signage/static/player.js
  - native/modules/signage/src/live.rs
---

## Decided
- Issue 1234: the browser confidence display greys its digits and writes the reason large, as touch panels grey theirs, because the old warning was 15 px beside digits a quarter of the screen wide. No speaker trial was done; the size was judged from the styling.
- After a restart the display shows Relay's cleared clock with a sentence saying why, not the old countdown, because the operator page and the panels already show the cleared one and two clocks that disagree are worse.
- Issue 1222: no last-success or failure history per signage screen was stored. The reports name only what is on screen now, so a skipped web page is never named, but a frame that loads an error or a refusal looks the same as one that works, so stored successes would be wrong. The operator is told to look at the screen.

## Tried and ruled out
- A readable heartbeat for every follower of the stage stream: the Android and Apple signage apps take any message on it that is not one of two known types for the clock, and would show a blank one.
- Repeating the whole clock state as the heartbeat: after a network stall the queued copies arrive together, and panels and apps would count from an old server time.

## Watch out
- A naming of the skipped item in the live report (in memory only) would be the smallest next step if operators ask for it.
