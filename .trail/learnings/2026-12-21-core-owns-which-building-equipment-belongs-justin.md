---
title: "Core owns which building equipment belongs to, so modules never keep or check it themselves"
author: Justin
date: 2026-12-21
branch: main
cost: { minutes: 16, tokens: 426671 }
id: l-bf44417a
scope: repo
status: active
replaces: l-c8a55bb3
src: agent
touches:
  - native/relay-core/src/screens.rs
  - native/relay-core/src/module.rs
  - native/relay-show/src/org.rs
  - native/relay-show/tests/org.rs
  - native/modules/dmx/src/settings.rs
  - native/relay-server/src/org_routes.rs
  - native/relay-server/tests/captions.rs
  - native/relay-core/tests/access.rs
  - app/static/relay-ui.js
  - app/static/components.css
---

## Decided
Issue 1028: the church and its buildings are tables in relay.db with random ids. Equipment still names its building by a field in the module's settings, but core owns that field: every settings write through the host carries it over from what was saved, and one core route sets it. A module only has to give each piece of equipment an id and draw the shared picker and tag. This keeps the rule in one place instead of in every module's cleaner.

In the code: `relay_core::screens::keep_buildings` (called by the `Host` settings writes), `GET /api/admin/buildings` `assigned`, `PUT /api/admin/buildings/equipment` `{module, list, id, building}`, `relayUI.buildingPicker` / `buildingTag`.

## Tried and ruled out
A route per module for assigning equipment: each would repeat the building check and the audit entry. The one core route is not that.
Each module's cleaner keeping the building field: easy to forget, and a page Save silently drops the assignment.

## Watch out
Equipment must be an object with an `id` in a list directly under the module's settings block, or the building is not carried over.
