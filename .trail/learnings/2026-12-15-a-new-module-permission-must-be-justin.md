---
title: "A new module permission must be added to the auth live test's permission table, and a new admin page needs its own captured page render"
author: Justin
date: 2026-12-15
branch: rf-monitor-module
cost: { minutes: 16, tokens: 190514 }
id: l-4c5bc493
scope: repo
status: active
src: agent
touches:
  - native/relay-rf/src/rtltcp.rs
  - native/relay-rf/src/sdr.rs
  - native/relay-rf/src/analysis.rs
  - native/relay-rf/src/mics.rs
  - native/relay-rf/src/lib.rs
  - native/modules/rf_monitor/Cargo.toml
  - native/modules/rf_monitor/src/settings.rs
  - native/modules/rf_monitor/src/watch.rs
  - native/modules/rf_monitor/src/store.rs
  - native/modules/rf_monitor/src/reader.rs
---

## Decided
A new module's permissions go into the independent permission table in the auth live test, and its admin template needs a captured page render, or run_all fails late.

## Watch out
- tests/test_auth_live.py lists every permission with its lowest role; a new module fails "every one is in the independent table" until added.
- native/relay-server/tests/pages needs a capture whose `uses` names the module's template; copy a module's capture and record with RELAY_RECORD_PAGES=1.
- The relay-rf hardware test times out under nextest (10 s) when a dongle is plugged in; that is not a module bug.
- run_all stops at clippy before any Python test, so a lint hides test failures.

In the code: tests/test_auth_live.py, native/relay-server/tests/pages/admin.html.c0b0f00001.json.
