---
title: "The Network page, gear registry and Connections now run in the Rust server, only with no app behind it"
author: Justin
date: 2026-12-02
branch: rust-767-boards
cost: { minutes: 26, tokens: 636276 }
id: l-cbc7c7fd
scope: repo
status: active
src: agent
---

## Decided
Justin, 2026-12-02, issue 767: finish the Network page (with the gear registry) and Connections in Rust. Both are mounted only when no app runs behind the server, because they ask every module for what it holds by name. Serial, Modbus and MQTT live in their own core crate, written on core's Net so traffic follows the operator's routes.
Connections ports storage, Test and the routes only. Neither server has a module that opens a saved connection, so there are no shared live handles and state is always null; the first module that needs one brings them.
The tables stay the Python migrations'; Rust only checks they are there.

## Tried and ruled out
Porting Python's shared-handle pool: nothing calls it, so it would be untested dead code.

## Watch out
A relay.db the Rust server made by itself has no gear, places or connections tables, so these routes are not mounted and the log says why.
A lock guard taken in an `if let` condition lives through the block (edition 2021) and made an axum handler's future not Send, reported only as "Handler is not implemented".
Not tried against real serial, Modbus or MQTT hardware.
In the code: native/relay-links, native/relay-server/src/network_routes.rs and connections_routes.rs, native/relay-show/src/gear.rs and netmap.rs.
