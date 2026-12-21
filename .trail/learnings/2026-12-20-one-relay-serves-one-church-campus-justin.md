---
title: "One Relay serves one church campus with several buildings, each with its own equipment, people and captions running at the same time"
author: Justin
date: 2026-12-20
branch: fix/security-alerts
cost: { minutes: 1, tokens: 162681 }
id: l-bc25680a
scope: repo
status: active
replaces: l-d782d006
src: agent
touches:
  - ".gitleaksignore"
  - apps/mobile/package-lock.json
  - apps/mobile/package.json
  - docs/mockups/access-review/demo.js
  - docs/mockups/access-review/session.js
  - docs/mockups/access-review/studies/layout.js
  - native/modules/cameras/tests/camera.rs
  - native/modules/intercom_remote/tests/remote.rs
  - native/modules/obs/tests/obs.rs
  - native/relay-server/tests/command_center.rs
---

## Decided
- Justin, 2026-12-19 and 2026-12-20, issue 715 (design talk, before any code): the organization is one church, with several buildings on its campus, such as a main sanctuary, a youth sanctuary and a fellowship hall.
- Equipment, crew, live transcription and translation, audio and mixers, NDI, ATEMs, and DMX/Art-Net and lighting can each be assigned to a building.
- Two or more buildings can run live captions at the same time, each with its own audio and languages.
- The organization and buildings must serve later features: a central management piece across installs, software licences, remote access from the phone app, and others.
- This replaces "one venue per install, roles apply to the whole install" from the user accounts decision of 2026-11-12.

## Tried and ruled out
- Captions as one set that switches between buildings: Justin wants them at the same time.
- Proposed by the agent, not agreed: building set on a place, a role per building on top of a church-wide role, a viewer link per building, stable random ids for the organization and each building.

## Watch out
- Captions were built as one engine with one schedule for the whole install, so captions per building is the largest piece.
- Permission checks were built to ask whether a person may do something, never to which thing, so access per building needs a building looked up on each route.
- Place names were made unique across the install, which stops two buildings each having a "Stage".
- The multi-campus dashboard in the issue's comment spans several Relays, so it belongs to the central management work.

In the code:
- native/relay-captions/src/engine.rs (Captions), native/relay-server/src/scheduler.rs (Scheduler)
- native/relay-auth/src/perms.rs (User::can), native/relay-server/src/accounts/mod.rs (user_for)
- app/migrations/0008_screens_places.sql (places_name index)
- native/modules/remote_access/src/cloud.rs (install_id from enrollment)
