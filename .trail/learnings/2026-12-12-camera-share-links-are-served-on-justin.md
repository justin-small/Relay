---
title: "Camera share links are served on their own plain port, and signage screens frame that page"
author: Justin
date: 2026-12-12
branch: cameras-4-share
cost: { minutes: 16, tokens: 256595 }
id: l-15ffa2b2
scope: repo
status: active
src: agent
touches:
  - native/modules/cameras/src/settings.rs
  - native/modules/cameras/tests/parsing.rs
  - native/modules/cameras/tests/camera.rs
  - native/modules/cameras/src/share.rs
  - app/modules/cameras/static/player.js
  - app/modules/cameras/static/view.js
  - app/modules/cameras/static/view.css
  - native/modules/cameras/src/widgets.rs
  - native/modules/cameras/src/routes.rs
  - native/modules/cameras/src/service.rs
---

## Decided
Issue 959. A share link is off until made, needs no sign-in, works on the local network only, and lives on a plain-HTTP port of its own so other pages and signage screens can embed it. Only a camera with a link can go on signage, because screens have no sign-in. Everyone who may view cameras sees whether a link exists; only managers can read it.

## Tried and ruled out
Giving a signage source a page address alone: signage drops any field its cleaner does not list, so the screen asked its own port and got "Not found". Tests passed; only opening a real screen showed it. Port 8095 for share links: the crew join page already uses it.

## Watch out
Core's content policy only lets a page frame Relay's own origin. A page that frames another port or site has to tell the hardening layer. A module's own port opens at startup, so switching the module on needs a restart.

In the code:
native/modules/cameras/src/share.rs, share port 8096 (share_port). clean_target in native/modules/signage/src/store.rs. x-relay-frames header in native/relay-server/src/harden/layer.rs.
