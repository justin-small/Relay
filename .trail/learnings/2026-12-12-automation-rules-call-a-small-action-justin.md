---
title: "Automation rules call a small action registry modules offer to the host, ahead of the command registry"
author: Justin
date: 2026-12-12
branch: cue-engine
cost: { minutes: 16, tokens: 528226 }
id: l-48b2f35d
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/automation.rs
  - native/relay-core/src/lib.rs
  - native/relay-server/src/automation.rs
  - native/relay-auth/src/perms.rs
  - native/relay-server/src/lib.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/tagacts.rs
  - native/modules/obs/src/lib.rs
  - native/modules/lighting/src/lib.rs
  - native/modules/reaper/src/lib.rs
---

## Decided
Issue 933 asked for rules built on the command registry (issue 324), which is not built. Modules offer actions and triggers to the host as capabilities, and core runs rules over whatever is offered, so it never names a module and a switched-off module drops out.
Loops are stopped by counting how many rules deep a firing is, plus a cooldown and a per-rule rate limit.
## Tried and ruled out
Waiting for the command registry: it would have blocked the whole issue.
## Watch out
A new module action is offered by the module itself; tag actions are wrapped, not copied. If the command registry lands, this registry should move onto it.
In the code: native/relay-core/src/automation.rs (offer_action, offer_trigger, event, Limiter), native/relay-server/src/automation.rs, native/relay-server/src/tagacts.rs (also).
