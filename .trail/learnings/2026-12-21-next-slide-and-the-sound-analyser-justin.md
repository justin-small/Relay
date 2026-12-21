---
title: Next slide and the sound analyser both failed against the real programs on this Mac
author: Justin
date: 2026-12-21
branch: fix/webgui-audit
cost: { minutes: 13, tokens: 274671 }
id: l-111dc10f
scope: repo
status: active
src: agent
touches:
  - native/modules/propresenter/src/control.rs
  - native/modules/prodmesh_rta/src/message.rs
  - docs/mock-server.md
  - tests/_live.py
---

## Decided
2026-12-21: tested a build of main against the installed programs. Two failures, neither fixed yet.
ProPresenter 22: after Relay (or its API) triggers a playlist item, the plain next trigger jumps to whatever presentation is selected in the ProPresenter window, not to the next slide of what is live. The active-presentation next call advances the live one. Reproduced against ProPresenter directly.
ProdMesh Remote RTA 0.8.0: Relay connects but understands none of its messages. The stream is /api/stream and it sends fast_db, slow_db, bands_db (31) and a signal object with a state field; Relay looks for spl, bands and a signal string.

## Watch out
Vista and REAPER both default to UDP 8000, so on one computer Vista's OSC input silently never opens.
In the code: native/modules/propresenter/src/control.rs (step), native/modules/prodmesh_rta/src/message.rs.
