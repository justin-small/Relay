---
title: "Network discovery keeps a device's old hardware addresses and neighbours when a search returns none"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 39, tokens: 354357 }
id: l-12349bba
scope: repo
status: active
src: agent
touches:
  - native/modules/unifi/src/service.rs
  - native/modules/unifi/tests/fake/mod.rs
  - native/modules/unifi/src/history.rs
  - native/modules/unifi/src/lib.rs
  - native/modules/unifi/src/routes.rs
  - app/modules/unifi/static/unifi.js
  - app/modules/unifi/templates/unifi_internet.html
  - app/modules/unifi/templates/unifi_console.html
  - native/modules/network_discovery/src/found.rs
  - native/modules/network_discovery/src/scope.rs
---

## Decided
An empty hardware-address or LLDP table from a device that still answers its name is treated as a timed-out read, so the earlier tables are kept.

## Tried and ruled out
Replacing the whole entry on each search: a slow switch dropped its links and they came back on the next search.

## Watch out
A neighbour that is really unplugged stays listed if it was the switch's last one. Telling the two apart needs the probe to report a failed table read separately from an empty one.

In the code: merge in native/modules/network_discovery/src/found.rs.
