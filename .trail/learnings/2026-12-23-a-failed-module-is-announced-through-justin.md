---
title: "A failed module is announced through automation triggers and the network alerts, not a new alert system"
author: Justin
date: 2026-12-23
branch: fix/xs-audit
cost: { minutes: 15, tokens: 327971 }
id: l-d7e69c11
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/access.rs
  - native/relay-core/src/module.rs
  - native/relay-core/src/registry.rs
  - native/relay-server/src/app.rs
  - native/relay-show/src/netwatch.rs
  - native/relay-server/src/netops_routes.rs
  - native/modules/unifi/src/routes.rs
  - native/modules/wireless_mics/src/routes.rs
  - app/static/netops.js
  - native/relay-server/src/automation.rs
---

## Decided
Module failures reach the operator two ways: the rule triggers for a module stopping and working again, and a "module stops working" kind among the network alerts, which already handles a delay, one alert button and clearing it.

## Tried and ruled out
A separate module alert with its own settings and button, because the network alerts already do all of that and the operator would have to set it up twice.

## Watch out
The network alerts need the Network page's tables, so on a server without them only the triggers work. Not tried against real gear.

In the code: netwatch KINDS "module", automation::watch_modules.
