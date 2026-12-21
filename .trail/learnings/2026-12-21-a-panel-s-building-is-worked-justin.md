---
title: "A panel's building is worked out by the server from the panel's network address, and each building's ProPresenter is just the computer assigned to it"
author: Justin
date: 2026-12-21
branch: main
cost: { minutes: 19, tokens: 694761 }
id: l-0899bde3
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/screens.rs
  - native/relay-show/src/org.rs
  - native/relay-core/src/caps.rs
  - native/modules/planning_center/src/settings.rs
  - native/modules/planning_center/src/follower.rs
  - native/modules/planning_center/src/lib.rs
  - native/modules/planning_center/src/routes.rs
  - native/modules/planning_center/src/feed.rs
  - native/modules/propresenter/src/follower.rs
  - native/modules/propresenter/src/settings.rs
---

## Decided
- Panels ask for lyrics without saying which panel they are, so the server finds the panel by the address it checked in from and fills in the building. This avoids a firmware change for both boards.
- There is no separate "primary computer per building" setting. A building's computer is the church primary when it is in that building, else the first computer assigned there.
- Service types are one church list plus optional per-building lists; a building with none follows the church list. One Planning Center account serves all buildings.

## Tried and ruled out
- A new per-building primary setting: a second place to keep what equipment assignment already says.

## Watch out
- Browser screens are not found by address; they name the building themselves.
- Captions schedule windows still use every followed plan until captions run per building.

In the code: `Panels::at_address`, `Streams::located`, `settings::building_computer`, `building_types`.
