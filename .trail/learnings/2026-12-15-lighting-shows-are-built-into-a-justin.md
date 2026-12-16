---
title: "Lighting shows are built into a copy of the QLC+ show file, and only the first colourless intensity channel counts as the dimmer"
author: Justin
date: 2026-12-15
branch: qlc-show-builder
cost: { minutes: 13, tokens: 254207 }
id: l-b2bbaf13
scope: repo
status: active
src: agent
touches:
  - app/modules/lighting/static/lighting.js
  - docs/modules.md
  - native/modules/lighting/src/qlcplus.rs
  - native/modules/lighting/tests/qlcplus.rs
  - tests/test_mock_devices_live.py
  - native/modules/lighting/src/builder.rs
  - native/modules/lighting/src/backend.rs
  - native/modules/lighting/src/routes.rs
  - native/modules/lighting/src/lib.rs
  - app/modules/lighting/templates/lighting.html
---

## Decided
QLC+'s web API cannot create scenes, chasers or shows, so Relay writes them into a copy of the show file that the admin downloads and opens. Nothing is loaded into the running QLC+, because loading replaces the running show. Channel meanings come from asking the running QLC+ about each patched channel, not from reading fixture definitions.

## Tried and ruled out
Treating every colourless intensity channel as a dimmer: on the real rig that set a mover's reset channel, another fixture's lamp channel and several effect speed channels to full. QLC+ describes them all the same way.

## Watch out
A fixture that lists a dimmer speed channel before its master dimmer (the Monoprice ellipsoidal does) gets the wrong one. Tried live against QLC+ 5 only; the production computer runs QLC+ 4.

In the code: native/modules/lighting/src/builder.rs, getChannelsValues in native/modules/lighting/src/qlcplus.rs.
