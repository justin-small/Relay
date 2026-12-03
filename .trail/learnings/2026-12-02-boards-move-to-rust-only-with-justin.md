---
title: "Boards move to Rust only with no app behind the server, with modules answering presses and live data by name"
author: Justin
date: 2026-12-02
branch: rust-767-boards
cost: { minutes: 5, tokens: 354332 }
id: l-43ff3987
scope: repo
status: active
src: agent
---

## Decided
The board pages and Boards admin routes are served by the Rust server only when no app runs behind it (and with Rust captions and the show). Modules offer a press, and optionally a waiting data fetch, as separate capabilities beside their widgets, so modules with no buttons or database did not change. Each press writes its own audit entry; core writes one only for its own route button.

## Tried and ruled out
Making the existing widget data hook async for signage's database read: it would have changed every provider and test. A second fetch capability does it.

## Watch out
With the app behind the server, widgets of modules still in Python would be drawn as off, which is why the live harness (it always runs the app) cannot test these routes; they are tested through the router with a stand-in module. Network page and Connections are what is left of issue 767.

In the code: native/relay-server/src/boards_routes.rs, board.press./board.fetch. in relay-core/src/caps.rs.
