---
title: "A helper program left by a crashed Relay is ended at the next start, only if its start time and command line still match"
author: Justin
date: 2026-12-23
branch: fix/com-audit
cost: { minutes: 26, tokens: 656392 }
id: l-4f060779
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/src/store.rs
  - native/modules/intercom/src/routes.rs
  - native/modules/intercom/src/live.rs
  - native/modules/intercom/src/watchdog.rs
  - app/modules/intercom/static/live.js
  - app/modules/intercom/static/health.js
  - app/modules/intercom/templates/admin.html
  - app/modules/intercom/static/intercom.js
---

## Decided
The media server and the tunnel program are written down when started (process id, start time, command line) and a matching
one is ended before the next start. Windows uses a kill-on-close job instead. Both live in core, since modules cannot
depend on each other.

In the code: relay_core::child (remember, end_leftover, job_for).

## Tried and ruled out
Killing by process id alone: ids are reused, so a stranger could be ended. A parent-death signal: needs unsafe code and
does not exist on macOS.

## Watch out
In the Node page tests a timer created inside a mocked tick does not run within that tick, and a page that pings on
welcome needs the test to answer with a pong before ticking past the dead-link wait.
