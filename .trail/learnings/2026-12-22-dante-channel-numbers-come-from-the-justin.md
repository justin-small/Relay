---
title: "Dante channel numbers come from the id in each channel's network announcement, not from list order"
author: Justin
date: 2026-12-22
branch: fix/1047-wrong-item
cost: { minutes: 40, tokens: 532631 }
id: l-0f0abbac
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/boards.rs
  - native/relay-server/src/boards_routes.rs
  - native/modules/audio_mixers/src/board.rs
  - app/static/layout-editor.js
  - app/static/boards.js
  - native/relay-show/tests/properties.rs
  - native/relay-show/tests/boards.rs
  - tests/js/boards_run.test.mjs
  - native/modules/lighting/src/settings.rs
  - native/modules/lighting/src/service.rs
---

## Decided
Issue 1047: meter levels and wireless mic channels were matched to names by sorted position, so channel 10 could read channel 2's level. Each announced channel carries its own number, so Relay reads that and never counts positions. Seen on this Mac with Dante Virtual Soundcard: a channel is announced twice, once under its custom name and once under its factory number, both with the same id; the factory one is marked default.
## Tried and ruled out
Asking each device over the control protocol for its channel list: not needed, the announcement already has the number.
## Watch out
Only verified against Dante Virtual Soundcard. A device that announces no id gets list-order numbers.
In the code: `_netaudio-chan._udp` TXT keys `id`, `default`; native/modules/dante/src/inventory.rs `numbers` and `names`; native/modules/wireless_mics/src/trace.rs.
