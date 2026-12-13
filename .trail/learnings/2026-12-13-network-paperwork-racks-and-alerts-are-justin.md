---
title: "Network paperwork, racks and alerts are core, while UPS watching and discovery are modules sharing a small read-only SNMP codec in core"
author: Justin
date: 2026-12-13
branch: network-racks-ups
cost: { minutes: 31, tokens: 704832 }
id: l-498019d6
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/netdocs.rs
  - app/migrations/0017_racks.sql
  - app/migrations/0018_netwatch.sql
  - native/relay-show/src/racks.rs
  - native/relay-show/src/gear.rs
  - native/relay-show/src/lib.rs
  - native/relay-auth/src/db.rs
  - native/relay-show/src/netwatch.rs
  - native/relay-show/src/netsnap.rs
  - native/relay-show/src/routecheck.rs
---

## Decided
Racks, printed lists, network alerts, snapshots and the pre-service check work from Relay's own gear and map, so they are core; a module adds to them by offering a capability. UPS monitoring and discovery talk to outside devices, so each is a module. Both speak SNMP v2c through a small codec in core, because a module cannot depend on another and cannot open its own socket, and the codec only takes a socket the router made.
On 2026-12-13 the racks and network change was merged without waiting for CI, on the user's instruction. Its failures were compared with earlier pull requests first.

## Tried and ruled out
The roboplc/snmp2 crate: it opens its own sockets, which would bypass the operator's port choice. SNMP v3: not built.

## Watch out
Not tried on a real UPS, switch or printer label sheet. The new pages were not looked at in a browser: the built-in browser rejects Relay's self-signed certificate and Playwright's Chromium was not installed.
A new database migration also has to be allowed for in the test that opens a database the old Python app made.

In the code: native/relay-core/src/snmp.rs, native/modules/ups, native/modules/network_discovery, native/relay-server/src/netops_routes.rs, app/static/racks.js
The mock devices, parent paging, hardening and signage live tests each hit the 300 s limit in CI on earlier pull requests too, though they pass on a Mac (hardening apart from its browser check). The workflow linter fails on version comments in workflows the change did not touch. The Linux Rust job stopped with "No space left on device" during cargo test; earlier runs got through it, so more test binaries may be what tips it over.
None of these is fixed.

In the code: tests/test_signage_live.py, tests/test_rust_hardening.py, .github/workflows/tests.yml
