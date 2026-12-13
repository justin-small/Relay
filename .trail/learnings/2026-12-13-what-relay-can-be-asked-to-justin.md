---
title: "What Relay can be asked to do lives in one command list that calls the existing web routes, so checks are not written twice"
author: Justin
date: 2026-12-13
branch: command-registry
cost: { minutes: 26, tokens: 882452 }
id: l-3e67231c
scope: repo
status: active
replaces: l-48b2f35d
src: agent
touches:
  - native/relay-core/src/commands.rs
  - native/relay-core/src/lib.rs
  - native/relay-core/src/automation.rs
  - native/relay-server/src/automation.rs
  - app/static/automation.js
  - native/relay-server/src/commands.rs
  - native/relay-server/src/schedules_routes.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/accounts/request.rs
  - native/relay-server/src/accounts/mod.rs
---

## Decided
Issue 324. The small action interface that automation rules used became the command registry, and most commands are a request to an existing route, sent in-process as the person with a pass that lives only for that request. This keeps each route's permission, validation, module switch and audit entry.

## Tried and ruled out
Writing a handler per command: it would copy every route's checks and drift from them. Keeping the automation action list beside a new registry: two lists of the same thing.

## Watch out
A route with its own sign-in check can refuse an in-process request, which has no socket (the alert routes required HTTPS and did). A command's permission must be its route's own; the live test compares them for viewer and operator. Settings screens, tests and scans are deliberately not commands.

In the code: relay-core/src/commands.rs, relay-server/src/commands.rs, show.rs account(), tests/test_commands.py, docs/modules.md "Commands".
