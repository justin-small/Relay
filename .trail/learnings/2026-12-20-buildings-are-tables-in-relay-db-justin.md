---
title: "Buildings are tables in relay.db with random ids, and equipment names its building by a field in the module's own settings"
author: Justin
date: 2026-12-20
branch: fix/security-alerts
cost: { minutes: 16, tokens: 325767 }
id: l-c8a55bb3
scope: repo
status: active
src: agent
touches:
  - app/migrations/0020_organization.sql
  - native/relay-auth/src/db.rs
  - native/relay-show/src/org.rs
  - native/relay-show/src/lib.rs
  - native/relay-show/src/screens.rs
  - native/relay-core/src/screens.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/org_routes.rs
  - native/relay-server/src/screens_routes.rs
  - native/relay-server/src/show.rs
---

## Decided
- Issue 1028: the church (organization) and its buildings are tables in relay.db, each with a random id made once; a building's name can change and its id never does and is never reused. Refs are org:relay:<id> and building:relay:<id>.
- Places belong to a building and are unique by name inside it. An upgrade makes one "Main building", renamed after the church the first time its name is saved.
- Module equipment carries a `building` ref in the module's own settings; none means the whole church. One core route moves it (and writes the audit entry) and removing a building walks the settings for that field, so a module needs no code for it.
- A church with one building shows no building UI: the shared picker draws nothing, and the Screens page shows only the church name and an "Add a building" button.

## Tried and ruled out
- A per-module route for assigning equipment: every module would repeat the building check and the audit entry.
- Making the legacy `place_add(name)` take a building: gear, boards and racks call it by name only, so it puts the place in the first building.

## Watch out
- A module's cleaner must keep the `building` field (checked with `relay_core::screens::building_uid`) or saving the module's settings drops it. Only Blackmagic does so far.
- Per-building captions, roles per building and the cloud's use of the refs are not done.

In the code:
- native/relay-show/src/org.rs, native/relay-server/src/org_routes.rs, app/migrations/0020_organization.sql, app/static/relay-ui.js (buildingPicker)
