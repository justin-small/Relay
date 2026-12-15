---
title: "Art-Net and sACN looks are checked against QLC+ on one Mac by having QLC+ echo what it receives, and its app must be closed before the DMX tests"
author: Justin
date: 2026-12-15
branch: dmx-module-934
cost: { minutes: 31, tokens: 862282 }
id: l-28697f7f
scope: repo
status: active
src: agent
touches:
  - native/relay-server/Cargo.toml
  - native/relay-server/src/modules.rs
  - native/relay-show/src/boards.rs
  - native/relay-server/src/boards_routes.rs
  - app/static/board.js
  - native/modules/dmx/src/monitor.rs
  - native/modules/dmx/src/service.rs
  - native/modules/dmx/src/settings.rs
  - app/modules/dmx/templates/dmx.html
  - native/modules/dmx/tests/dmx.rs
---

## Decided
The DMX module (issue 934) was proved against QLC+ on the same Mac. To read what QLC+ received, have it echo the universe out over OSC to a small listener on loopback.
## Tried and ruled out
Reading QLC+'s web API channel values: passthrough input values do not show there, so a working path looks dead.
## Watch out
A running QLC+ holds the Art-Net and sACN ports, and the DMX module's Rust tests then time out waiting to hear a universe. On one computer, Relay's Art-Net listener takes unicast to 127.0.0.1 ahead of QLC+, so a look sent to that address may never reach it.
In the code: native/modules/dmx/src/service.rs, native/modules/dmx/tests/dmx.rs. Ports 6454 and 5568; OSC output plugin line 1 is loopback.
