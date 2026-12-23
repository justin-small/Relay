---
title: "A module whose start fails is stopped and withdrawn, so a module that must stay up to show guidance returns Ok"
author: Justin
date: 2026-12-23
branch: fix/core-audit
cost: { minutes: 22, tokens: 563067 }
id: l-e58ee323
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/config.rs
  - native/relay-config/src/private.rs
  - native/relay-config/src/secretbox.rs
  - native/relay-core/src/fanout.rs
  - native/relay-core/src/registry.rs
  - native/relay-core/src/module.rs
  - native/modules/ndi/src/lib.rs
  - native/relay-config/src/settings.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/automation.rs
---

## Decided
The registry gives a module's start a time limit. An error, panic or hang stops it, withdraws everything it offered, and shows the failure on the Modules page. A module that can still do something useful without its dependency (NDI without the runtime installed) returns Ok and reports the problem through its health.
## Tried and ruled out
Leaving a failed module running: its half-made offers stayed visible to other modules. Keeping NDI's old error return: the new cleanup would have removed the page that tells the operator to install the runtime.
## Watch out
Before adding a `?` to a module's start, ask whether the operator still needs the module's page when that step fails.
In the code: native/relay-core/src/registry.rs (start_one), native/modules/ndi/src/lib.rs (start).
