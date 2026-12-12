---
title: "A test for two writers racing on settings must pause between writes and keep the other side running, or it passes on broken code"
author: Justin
date: 2026-12-12
branch: main
cost: { minutes: 4, tokens: 46239 }
id: l-16eb93f7
scope: repo
status: active
src: agent
touches:
  - docs/mock-server.md
  - native/modules/cameras/Cargo.toml
  - native/modules/cameras/src/onvif.rs
  - native/modules/cameras/src/ptz.rs
  - native/modules/cameras/tests/camera.rs
  - native/modules/cameras/tests/fake/mod.rs
  - native/modules/cameras/tests/ingest/mod.rs
  - native/modules/cameras/tests/moves.rs
  - native/relay-server/examples/relay-mock/devices.rs
  - native/relay-server/examples/relay-mock/main.rs
---

## Decided
The regression test for a lost settings write counts in one field while the other writer loops until the counting is done, with a short uneven pause before each count.
## Tried and ruled out
A fixed number of rounds on each side passed on the broken code: saving an unchanged value is so much faster than a real write that the two barely overlapped. Back-to-back writes also passed: the writing thread took the lock again at once and starved the other. A bigger settings object alone did not help.
## Watch out
Run a race test against the old code before trusting it. With the pause it failed 5 of 5 times there.
In the code: saving_presets_does_not_undo_a_change_made_meanwhile in native/modules/cameras/tests/moves.rs.
