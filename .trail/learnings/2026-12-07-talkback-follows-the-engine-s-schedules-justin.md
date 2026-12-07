---
title: "Talkback follows the engine's schedules through a core windows capability, and a lane the operator started by hand before a service is never stopped by it"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 16, tokens: 294557 }
id: l-b5c8a202
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/scheduler.rs
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/follow.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/tests/properties.rs
  - native/modules/talkback/tests/talkback.rs
  - native/app/modules/talkback/static/talkback.js
---

## Decided
Issue 841: lanes follow the schedules picked for the engine (`engine_schedules`), read through a new core capability `core.schedule_windows`, so the module names no scheduler. Following is off by default because a started lane is billed. Manual wins: a hand start before a service is left alone unless the lane's "also stop it" is on; a hand start inside a service stops at its end; a stop by hand holds until the next service; a service deleted or moved mid-run releases the lane instead of cutting it.

## Tried and ruled out
Reading the captions scheduler from the module: a module cannot depend on relay-server.

## Watch out
Tests must not call `start_module` for schedule work: it starts the real-clock timer, which fights the test's own ticks. Call `service.bind()` and `follow_tick(now)`. `tests/test_mock_devices_live.py` fails to start its mock within 5 s under run_all on this Mac with or without this change.

In the code: native/modules/talkback/src/follow.rs (`decide`), native/relay-core/src/caps.rs (`SCHEDULE_WINDOWS`), native/relay-server/src/scheduler.rs (`windows_between`).
