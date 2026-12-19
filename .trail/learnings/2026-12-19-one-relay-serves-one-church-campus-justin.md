---
title: "One Relay serves one church campus with several buildings, and each building has its own equipment, people and captions"
author: Justin
date: 2026-12-19
branch: main
cost: { minutes: 1, tokens: 1597 }
id: l-d782d006
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/src/engine.rs
  - native/relay-server/src/scheduler.rs
  - native/relay-auth/src/perms.rs
  - native/relay-server/src/accounts/mod.rs
  - app/migrations/0008_screens_places.sql
---

## Decided
- Justin, 2026-12-19, issue 715 (design talk, before any code): the organization is one church, with several buildings on its campus, such as a main sanctuary, a youth sanctuary and a fellowship hall.
- Equipment, crew, live transcription and translation, audio and mixers, NDI and ATEMs can each be assigned to a building.
- This replaces "one venue per install, roles apply to the whole install" from the user accounts decision of 2026-11-12.

## Tried and ruled out
- Nothing ruled out by Justin. Proposed by the agent, not agreed: building set on a place, a role per building on top of a church-wide role, a viewer link per building.

## Watch out
- Justin had not said whether two buildings need captions at the same time or one set that switches between buildings; ask before designing captions.
- Captions were built as one engine with one schedule for the whole install, so captions per building is the largest piece.
- Permission checks were built to ask whether a person may do something, never to which thing, so access per building needs a building looked up on each route.
- Place names were made unique across the install, which stops two buildings each having a "Stage".
- The multi-campus dashboard in the issue's comment is separate: it spans several Relays.

In the code:
- native/relay-captions/src/engine.rs (Captions), native/relay-server/src/scheduler.rs (Scheduler)
- native/relay-auth/src/perms.rs (User::can), native/relay-server/src/accounts/mod.rs (user_for)
- app/migrations/0008_screens_places.sql (places_name index)
