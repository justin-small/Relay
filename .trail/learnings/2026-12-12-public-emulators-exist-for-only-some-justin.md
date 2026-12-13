---
title: "Public emulators exist for only some of the gear Relay talks to, so our own fakes stay the base"
author: Justin
date: 2026-12-12
branch: cameras-1-rtsp
cost: { minutes: 10, tokens: 150190 }
id: l-a1fac37b
scope: repo
status: active
src: agent
touches:
  - README.md
  - app/modules/cameras/static/cameras.js
  - app/modules/cameras/static/player.js
  - app/modules/cameras/static/view.css
  - app/modules/cameras/static/view.js
  - app/modules/cameras/templates/cameras.html
  - app/modules/signage/static/player.js
  - app/static/layout-render.js
  - app/static/layout.css
  - native/modules/cameras/src/lib.rs
---

## Decided
A search on 2026-12-12 for outside emulators to check our fakes against found candidates for X32/M32, ATEM, Videohub, HyperDeck, ONVIF cameras and Dante. Justin wants every finding shown and does the dismissing.

## Tried and ruled out
No public emulator turned up for WING, Allen & Heath, Yamaha, Shure, UniFi, Planning Center, ProPresenter, OBS or TheLightingController. OBS, REAPER, QLC+ and Tally Arbiter can be run for real instead.

## Watch out
None of the candidates had been run, only their descriptions read. Several have no licence, and some are GPL, so their code must not be copied into Relay.

In the code: findings are in docs/fake-server-research.md (uncommitted when this was written); our own fake server is described in docs/mock-server.md.
