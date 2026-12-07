---
title: "Talkback work is ordered as 17 numbered issues, and a module's public viewer page is an open design question"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 1, tokens: 1242 }
id: l-93c8c21a
scope: repo
status: active
src: agent
touches:
  - AGENTS.md
  - native/relay-core/src/schedules.rs
  - native/relay-core/src/module.rs
  - native/modules/talkback/src/lib.rs
---

## Decided
Justin, 2026-12-06: the open Talkback issues carry a `[n/17]` title prefix in build order (#844, #845, #846, #847, #842, #98, #841, #95, #96, #97, #843, #839, #840, #716, #809, #827, #100). Lanes come before the panel, schedule and viewer; docs go last. Each issue has a Rust requirements section from AGENTS.md and a "For this issue" gap list. New: #839 keyword alerts, #840 alerts as Host events and a core capability, #841 schedule start with a lead time, #842 lanes, #843 people in several lanes.
## Tried and ruled out
Nothing was built; this was planning only.
## Watch out
#97 may need a new core seam: a module's routes sit under its admin route_prefixes, so a module serving a public viewer-port page is unverified. The scheduling logic is already in core, so #841 needs no new seam unless the module cannot reach the plan through Host. In the code: native/relay-core/src/schedules.rs (windows), native/relay-core/src/module.rs, native/modules/talkback/src/lib.rs.
