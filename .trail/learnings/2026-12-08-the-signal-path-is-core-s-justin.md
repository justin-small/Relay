---
title: "The signal path is core's walk over cables and routes, with modules adding the steps only they know"
author: Justin
date: 2026-12-08
branch: signal-map
cost: { minutes: 18, tokens: 330538 }
id: l-a1a12b20
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/trace.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/network_routes.rs
  - native/relay-show/src/lib.rs
  - native/relay-server/src/app.rs
  - native/modules/signalmap/src/patch.rs
  - native/modules/signalmap/src/routes.rs
  - native/modules/signalmap/src/lib.rs
  - native/modules/blackmagic/src/lib.rs
  - native/modules/blackmagic/src/service.rs
---

## Decided
Issue 821. Core builds one graph and walks it; a module that is on offers its own hops under a provided name and withdraws them when off, so core names no module. Where nothing is known the walk says so rather than inferring a link between a connector and a channel: only the module that owns the device can say which connector a signal is on.
Issues 262 and 263 were already built when picked up again and only needed checking (262 also got file upload).
## Tried and ruled out
Matching connectors to channels in core by name or number: Videohub labels do not match connector names. Following network and power cables, or this computer's own adapters: they flood the picker and carry no single signal.
## Watch out
Only Blackmagic and the Signal map offer hops so far. Not tried on real gear.
In the code: native/relay-show/src/trace.rs, relay_core::caps::TraceSource, native/relay-server/src/network_routes.rs (signal_graph).
