---
title: "Module switches move to Rust only with no app running, and Connections cannot move until Rust has serial, Modbus and MQTT"
author: Justin
date: 2026-12-02
branch: rust-767-core-routes
cost: { minutes: 5, tokens: 100120 }
id: l-bca18699
scope: repo
status: active
src: agent
touches:
  - app/serialio.py
  - app/modbus.py
  - app/mqttclient.py
  - docs/rust-server.md
---

## Decided
The module list and switch are served by the Rust server only when no app runs behind it, because the app holds the modules that are not in Rust and a partial list would hide them. Screens and places are served with the Rust captions and Rust alerts, which they need for "open now" and flash.

## Tried and ruled out
Porting the Connections routes by themselves: Rust has no serial, Modbus or MQTT transport, so Test and live state would be missing.

## Watch out
Boards still need a press hook and a follow hook on modules before their routes can move; only the widgets hook exists.

In the code: modules_routes.rs, screens_routes.rs, app/serialio.py, app/modbus.py, app/mqttclient.py, docs/rust-server.md "#767".
