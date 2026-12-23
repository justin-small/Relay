---
title: "Removing the oldest building hands the next one's caption settings to the church, and is refused while captions run"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 26, tokens: 507598 }
id: l-92090314
scope: repo
status: active
src: agent
touches:
  - app/static/audit.js
  - app/static/network_channels.js
  - app/static/oauth.js
  - app/static/rundown.js
  - app/static/board-live.js
  - app/static/board.js
  - app/templates/board.html
  - native/relay-show/src/alerts/mod.rs
  - native/relay-show/tests/common.rs
  - native/relay-show/tests/alerts.rs
---

## Decided
The oldest building always uses the church's own caption settings, so removing it copies the next building's own settings up into them. Removal is refused while captions run in the removed or promoted building. Settings are written before the building row is deleted, so a failed write changes nothing. Saved serial/Modbus/MQTT connections are stated as unused on their page rather than given a consumer, since no module needs one yet.

In the code: campus::promote, org::can_delete, org_routes::remove.
The "not answering" alert covers a device that disappears from a working source only if its ID is in "Only these devices" and Relay has kept it as gear.

## Watch out
RELAY_RECORD_PAGES=1 rewrites the board page fixtures from pretty JSON to one line each. When only the template changed, restore them and edit the html string instead.
With no IDs chosen, an NDI or Dante device that simply stops announcing still raises nothing.

In the code: native/relay-show/src/netwatch.rs (missing), native/relay-server/src/netops_routes.rs (watch).

## Tried and ruled out
Alerting for every kept NDI or Dante device that is absent: gear that was retired stays kept, so it would alarm for good.
