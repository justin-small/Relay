---
title: "Crew check-in trusts the LAN address, keeps no position, and keeps arrivals for 36 hours instead of clearing them when the plan changes"
author: Justin
date: 2026-12-23
branch: fix/1075-1078-audit
cost: { minutes: 53, tokens: 946399 }
id: l-b3703020
scope: repo
status: active
replaces: l-ea2d1b62
src: agent
touches:
  - native/modules/intercom_remote/src/remote.rs
  - native/modules/intercom_remote/src/lib.rs
  - native/modules/intercom_remote/src/mixbus.rs
  - native/modules/intercom_remote/src/routes.rs
  - native/modules/intercom_remote/src/media.rs
  - app/modules/intercom_remote/static/remote.js
  - app/modules/intercom_remote/static/phone.js
  - tests/js/intercom_remote.test.mjs
  - native/modules/intercom_remote/tests/remote.rs
  - native/modules/talkback/src/routes.rs
---

## Decided
Unchanged from Justin's choices: a phone is on the church network when its request reaches Relay from a private LAN address (loopback does not count), the geofence needs a tap, no coordinates are kept, and arrivals are shown per followed plan (by date with no plan).
Changed: a new plan no longer deletes arrivals. They are only hidden under the new plan's key and are removed once 36 hours old. Deleting by plan key lost people who had arrived when the followed plan moved away and back.

## Tried and ruled out
- Deleting arrivals when another plan takes over: the audit found it lost arrivals.
- Midnight reset: two services in a day would share arrivals.

## Watch out
Through a reverse proxy every peer is loopback, so only the tap works. Not tried on a real phone.

In the code: `native/modules/crew/src/checkin.rs`, `store.rs` (`ARRIVAL_KEPT_S`, `forget_old_arrivals`).
