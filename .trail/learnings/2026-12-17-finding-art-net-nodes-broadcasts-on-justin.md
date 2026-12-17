---
title: "Finding Art-Net nodes broadcasts on the real network, so its test must look for its own fake node by address"
author: Justin
date: 2026-12-17
branch: main
cost: { minutes: 8, tokens: 114416 }
id: l-480c1097
scope: repo
status: active
src: agent
touches:
  - native/modules/dmx/src/packet.rs
  - native/modules/dmx/src/settings.rs
  - native/modules/dmx/src/service.rs
  - native/modules/dmx/src/routes.rs
  - native/modules/dmx/tests/dmx.rs
  - native/modules/dmx/tests/properties.rs
  - app/modules/dmx/templates/dmx.html
  - app/modules/dmx/static/dmx.js
  - docs/modules.md
  - native/modules/dmx/src/output.rs
---

## Decided
Node discovery (Find nodes on the DMX page) sends an ArtPoll broadcast plus a direct poll to each address the operator lists, and the test looks for its fake node by IP rather than taking the first node listed.

## Tried and ruled out
Asserting on the first node in the list: on a lighting network the broadcast reaches real nodes, and the real node at 10.10.0.103 answered first, so the test failed on a machine plugged into the show network.

## Watch out
A second socket on the Art-Net port shares unicast replies with the listener, so a reply may reach either; both feed the same node list. All Art-Net port tests stay in one test function because two tests binding 6454 in parallel would split packets.

In the code: native/modules/dmx/tests/dmx.rs (art_net_is_heard), native/modules/dmx/src/service.rs (discover, node_heard).
