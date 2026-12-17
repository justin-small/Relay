---
title: "On Network 11.1 the console's own history reports are empty, and snapshots do not see module settings"
author: Justin
date: 2026-12-17
branch: main
cost: { minutes: 23, tokens: 197302 }
id: l-dacb962a
scope: repo
status: active
src: agent
touches:
  - native/modules/network_discovery/src/service.rs
  - native/modules/network_discovery/tests/discovery.rs
  - unifi-test.env
  - native/relay-server/src/netops_routes.rs
  - native/modules/unifi/src/controller.rs
  - tests/_live.py
  - native/modules/network_discovery/src/lib.rs
  - native/modules/network_discovery/src/routes.rs
  - native/relay-core/src/snmp.rs
  - native/modules/unifi/src/routes.rs
---

## Decided
Checked 2026-12-17 against the church's real console (Network 11.1.65), read-only, with the API key alone. Everything Relay polls answers (gear, clients, health, topology, system log, integration API). The console's own history does not: every `stat/report` window (5-minute, hourly, daily, gateway, speed test) returns an empty list over 1 to 90 days, even though sysinfo says it keeps data. So Relay's own stored internet history is the only history, and the speed-test list stays empty.

## Tried and ruled out
Other speed-test paths: `stat/speedtest` and `cmd/devmgr` are 404. `stat/event` is 404 and `rest/alarm` is 400, as before; the system log (v2 `system-log/all`, thousands of entries) is where events live, but Relay's events list stayed empty in a short run.

## Watch out
- Network snapshots read module settings from the wrong place (`modules.<key>` instead of the top level of the config), so every snapshot holds defaults and compare never reports a settings change. Fixing it must strip secret settings: network discovery's `public()` does not hide the SNMP community.
- UniFi gives the gateway's public address as its IP, so the map shows that instead of its LAN address.
- A non-UniFi switch seen by SNMP but also listed as a UniFi client is named by its MAC, not its SNMP name, and gets no ports or cables.
- LLDP port ids are often raw MACs; `port_name` in the discovery service shows them as MAC or hex.

In the code: native/relay-server/src/netops_routes.rs (settings_now), native/modules/unifi/src/controller.rs (speedtests, wan_report), native/modules/network_discovery/src/service.rs (port_name).
