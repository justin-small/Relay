---
title: "The Network page moves to Rust as one piece with the gear registry, and the stream-mix report names its files in the Relay time zone"
author: Justin
date: 2026-12-02
branch: rust-767-core-routes
cost: { minutes: 9, tokens: 193068 }
id: l-12d0fb75
scope: repo
status: active
src: agent
touches:
  - native/relay-audio/src/mixreport.rs
  - app/network_map.py
  - app/gear.py
  - app/mixreport.py
---

## Decided
- Issue 767: the stream-mix report is in Rust. Its session files and CSV times use the Relay time zone (the setting), not the
  machine's, because the Rust captions already name their runs that way and the two should agree.
- The Network page was left whole rather than ported route by route.

## Tried and ruled out
- Porting only the cable, label, place or port-rename routes: they look small but each looks gear up through the stored gear
  registry and its map ids, so they need the registry and most of the map first (about 2,700 lines of Python with the traffic
  routes overview and discovery).

## Watch out
- Connections still need Rust serial, Modbus and MQTT transports before their routes.
- The Python app and the Rust server name a no-session day file differently only if the machine zone differs from the setting.

In the code: native/relay-audio/src/mixreport.rs, native/relay-server/src/system_routes.rs, app/network_map.py, app/gear.py.
