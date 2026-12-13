---
title: "Panels show signage pictures as ready-sized JPEGs the server renders, decoded by the P4's hardware, and skip everything that is not a picture"
author: Justin
date: 2026-12-13
branch: signage-204-rest
cost: { minutes: 27, tokens: 640494 }
id: l-cce95ff9
scope: repo
status: active
src: agent
touches:
  - app/modules/signage/migrations/0005_rotation_windows_countdown.sql
  - native/modules/signage/src/item.rs
  - native/modules/signage/src/countdown.rs
  - native/modules/signage/src/lib.rs
  - native/modules/signage/src/store.rs
  - native/modules/signage/src/routes.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/app.rs
  - app/modules/signage/static/player.js
  - app/modules/signage/templates/admin.html
---

## Decided
Issue 211. The panel feed names each picture by file, fit and seconds; the panel builds the URL at its own pane size and Relay renders a baseline JPEG for exactly that size, cached and bounded. Pane sides are whole 16-pixel blocks so the hardware decoder pads nothing. Videos, web pages and countdowns are skipped; live-view takeovers are ignored.
Justin, 2026-12-13, on issue 818: "I don't want multiple schedule locations". A signage playlist item now names one central schedule (or is always shown) and has no days or times of its own. Its first and last day stay.

## Tried and ruled out
Server-built URLs with the size sent on the stream request: the stream would have had to know each pane's size.
Decoding PNG or GIF on the panel: more memory and code than resizing once on the server.
Days of the week and a time window typed on each item: built first, rejected for the reason above.

## Watch out
Picture colour order and the fade were not seen on a real JC8012P4A1C: none was plugged into desktop-3f, only the 7" panel.
In the code: native/modules/signage/src/panel.rs, firmware/relay-display/main/signage_view.cpp.
Signage screen slots, older than this, can still take their own days and times.
In the code: native/modules/signage/src/store.rs (schedule_closed), item.rs.
