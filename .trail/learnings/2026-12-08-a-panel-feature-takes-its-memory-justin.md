---
title: "A panel feature takes its memory only when its view is shown, and the whole emulator suite runs before a firmware merge"
author: Justin
date: 2026-12-08
branch: rate-limit-and-404s
cost: { minutes: 10, tokens: 210045 }
id: l-50c8fff7
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/pages.rs
  - app/templates/_load_guard.html
  - native/relay-server/src/harden/limits.rs
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/src/harden/mod.rs
  - app/static/security.js
  - native/relay-server/src/web/statics.rs
  - native/modules/crew/src/routes.rs
  - app/templates/admin.html
  - app/modules/crew/templates/crew.html
---

## Decided
- Parent paging allocates its state, reply buffer and TLS task stack the first time a paging pane shows, not at boot.
## Tried and ruled out
- Allocating at boot: the emulator has no PSRAM, so about 40 KB of internal RAM went and a second feed got no event buffer (five two-feed tests failed). It was merged because only the new emulator tests had finished.
## Watch out
- The update tests error, not fail, until an update image exists: run tests/build_update.py --native on the build machine (it reads .github/workflows/firmware.yml, so copy that too).
- The whole emulator suite takes about 27 minutes.
In the code: firmware/relay-display/main/paging_client.cpp begin().
