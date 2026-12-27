---
title: "Find devices asks each module how to recognise its own gear, and adds through the module's own page request"
author: Justin
date: 2026-12-27
branch: docs/tally-learning-1245
cost: { minutes: 1, tokens: 10713 }
id: l-da1f0d51
scope: repo
status: active
src: agent
touches:
  - README.md
  - docs/modules.md
  - native/modules/network_discovery/Cargo.toml
  - docs/guide/src/33-admin-panel.md
---

## Decided
The user asked for one button that finds everything on the network, says what it is and adds it to the right module. Each module declares its own signs and builds its own add request; the discovery module only scans and weighs. An answer in a product's own protocol settles what a device is; open ports, makers and announcements are only clues that add up. Adding runs the module's normal request as the person who pressed Add, so its checks and audit entry still apply.

In the code: `relay_core::finds`, `relay_core::guess`, `signs()`/`adopt()` in each module's `src/finds.rs`, tests in `native/relay-server/tests/finds.rs`.

## Tried and ruled out
Giving a module its public settings to add to: panel buttons hides its button targets there, so saving the list back would have wiped existing buttons. Dropping every setting a module calls secret also fails: lighting names its whole program list as secret, so adding one program removed the others. Only secrets that are plain text are left out.

## Watch out
The accuracy figure comes from a hand-written list of 42 devices, not real gear. REAPER, Ableton, ProdMesh RTA, Open Sound Meter, Furman, Vista and Lightkey have no signature to look for. Never probe ports 9100 to 9109: printers print what they receive.
The server's fuzz lock file is not committed and can go stale: a LiveKit build error there means its versions no longer match the server's own lock file.
