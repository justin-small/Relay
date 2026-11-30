---
title: "Issue 682 ports Alert events out to Rust behind the Rust alerts, hearing them through one core capability"
author: Justin
date: 2026-11-30
branch: main
cost: { minutes: 6, tokens: 217505 }
id: l-ac8b08ac
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/Cargo.lock
  - native/modules/obs/src/machine.rs
  - native/modules/planning_center/src/client.rs
  - native/modules/planning_center/src/lib.rs
  - native/modules/planning_center/src/publishing.rs
  - native/modules/planning_center/tests/publishing.rs
  - native/modules/youtube/Cargo.toml
  - native/modules/youtube/src/account.rs
  - native/modules/youtube/src/http.rs
---

## Decided
Issue 682: the Alert events out module is a crate (`native/modules/alert_events`). It hears the alerts through a new core capability, `core.alert_events` (`AlertEventsCap`: `listen`, `unlisten`, `buttons`), which the server provides while it runs the Rust alerts; the module's listener only queues, and one worker sends in order. The module is mounted only with `RELAY_RUST_SHOW` (as Crew is with `RELAY_RUST_CREW`), so an install that keeps the app's alerts keeps the app's module too. Settings are Python's, so config.json loads unchanged.

## Tried and ruled out
Mounting it always, like YouTube: without the Rust alerts it would answer the admin routes from a module that hears nothing, in front of the app's working one.
Mocks: the webhook goes to a real HTTP server on loopback and OSC to a real UDP socket, in the crate's tests and in `tests/test_alert_events_live.py`.

## Watch out
A button's alert level defaults to `urgent`, not `info`: the OSC `alert/sent` carries it.
Health detail is a `&'static str`, so the last error's sentence is on the admin page (`last_error`), not in the health line.
The listener runs on the sender's thread while the alerts hold their listener list: it must only `try_send`.
In the code: native/modules/alert_events, native/relay-core/src/caps.rs (ALERT_EVENTS), relay-server/src/modules.rs, docs/rust-server.md "Alert events out (#682)".
