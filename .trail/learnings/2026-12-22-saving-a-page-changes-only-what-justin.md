---
title: "Saving a page changes only what it names, so leaving something out never deletes or resets it"
author: Justin
date: 2026-12-22
branch: fix/1045-settings-wipes
cost: { minutes: 29, tokens: 587105 }
id: l-3af2b0a2
scope: repo
status: active
src: agent
touches:
  - app/static/relay-ui.js
  - app/modules/ups/static/ups.js
  - app/static/network_map.js
  - app/templates/admin.html
  - native/relay-captions/src/engine.rs
  - native/relay-captions/src/redact.rs
  - native/relay-captions/tests/redact.rs
  - native/relay-server/src/campus.rs
  - native/relay-server/src/captions.rs
  - native/relay-show/src/netmap.rs
---

## Decided
Issue 1045: a page often draws only part of what is stored (only switches, only listed playlists, only what a switched-on module offers, nothing before the first load). So the server keeps what a save does not mention, and removals are sent by name. Anything that could not be read is unknown, never empty.

## Tried and ruled out
Treating the posted list as the whole truth: it erased racks holding other gear, units, playlists and followed service types.

## Watch out
When the Planning Center token changes, followed types and channels are kept if any followed service type is visible to the new token (taken as the same organisation); otherwise they are cleared.
In the code: placesBody in app/static/network_map.js, save_closets in relay-show gear, same_organisation in the planning_center routes.
