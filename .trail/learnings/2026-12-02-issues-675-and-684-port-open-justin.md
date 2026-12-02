---
title: Issues 675 and 684 port Open Sound Meter and ProdMesh RTA to Rust through a core metering capability and a multicast option on routed UDP
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 8, tokens: 277145 }
id: l-f3b2b05c
scope: repo
status: active
src: agent
touches:
  - native/modules/prodmesh_rta/src/service.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/net/netsock.rs
---

## Decided
Issues 675 and 684: both sound modules are crates that publish into the Rust audio bus's `Metering` through a new `core.metering` capability, so they are mounted only with `--rust-audio` (as Tally Arbiter needs `--rust-show`). Multicast went into core's routed UDP (`UdpOptions::group`) rather than into the module, because a module may not open sockets.
## Tried and ruled out
Binding the multicast socket to the port's unicast address: Linux and macOS never deliver a group's packets to it, so the router binds the group address (Windows binds the interface address).
## Watch out
`Metering::register_source` was async because it reports to the bus; the capability needs register then publish in order, so it was split into sync `add_source`/`remove_source` plus a spawned report. Multicast delivery cannot be tested in a sandbox (no route), so only the binding is asserted.
In the code: native/relay-core/src/caps.rs (METERING), native/relay-server/src/net/netsock.rs, native/modules/open_sound_meter, native/modules/prodmesh_rta.
