---
title: "Caption panels are moving completely to the 10-inch Waveshare ESP32-P4, which ends the pause on it"
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 20, tokens: 345878 }
id: l-4a0e2868
scope: repo
status: active
replaces: l-05f58ad6
src: agent
touches:
  - native/relay-server/src/gate.rs
  - native/modules/intercom_remote/src/routes.rs
  - native/relay-server/src/net/serve.rs
  - native/relay-server/src/lib.rs
  - native/relay-server/src/audio/mod.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/web/streams.rs
  - native/relay-server/src/tally.rs
  - native/relay-server/src/schedules_routes.rs
  - native/relay-server/src/settings_routes.rs
---

## Decided
- The user (2026-12-05): panels will move completely over to the ESP32-P4-WIFI6-Touch-LCD-10.1, so new panel features can be designed for its hardware. This reverses the 2026-11-10 pause.
- As of this note the code still treats the board as on hold; lifting it is not done yet.
- Still true from before: firmware is stored per board and read from the image's chip id; a panel that reports no board is a CrowPanel; rotation set at the panel or in admin uses a revision; Reboot goes on the event stream only.

## Watch out
- Do not scope new panel views to the 7-inch screen size.
- The 10-inch has never been on a bench and its image had not finished a compile.

In the code: firmware/relay-display/build.sh (on_hold), native/relay-show/src/firmware.rs (BOARDS on_hold), firmware/relay-display/README.md "Boards"; issue #114.
