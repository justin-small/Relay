---
title: "Issue 767 is ported in groups, starting with viewer pages, overlays and preferences, and the pages move only with the Rust captions"
author: Justin
date: 2026-12-02
branch: rust-767-core-routes
cost: { minutes: 9, tokens: 289043 }
id: l-dc84b3d7
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/overlays.rs
  - native/relay-server/src/viewer.rs
  - docs/rust-server.md
  - app/overlays.py
---

## Decided
Issue 767 is too large for one change (about 70 routes). The first group is the viewer pages, broadcast overlays, preference writes and the health check. The pages and overlays are served only with the Rust captions, because they need to know what is live and who owns writes to the settings file; the musicians' alert page also needs the Rust alerts.

## Tried and ruled out
Naming the OBS and lighting modules in the server for their pages on the screen address: each module offers its own path as a capability and the server redirects to it.

## Watch out
"On the operator port" is read as "came over TLS" in the Rust server. Boards, screens and places, the network page, module switches, connections, devices, mix report, no-sound, state and URLs are still only in the app.

In the code: native/relay-server/src/viewer.rs, relay-show/src/overlays.rs, caps::ScreenPage, docs/rust-server.md "#767".
