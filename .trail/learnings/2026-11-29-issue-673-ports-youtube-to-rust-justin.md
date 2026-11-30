---
title: "Issue 673 ports YouTube to Rust with Google sign-in inside the module, Planning Center offering its Publishing calls by name, and the same settings in config.j…"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 16, tokens: 470991 }
id: l-359d1707
scope: repo
status: active
src: agent
touches:
  - app/oauth.py
  - docs/rust-server.md
---

## Decided
Issue 673: the YouTube module is a crate (`native/modules/youtube`) written directly against the YouTube Data API and Google's sign-in, not on a Google client crate. The sign-in (device flow with the church's own app, relay-cloud's start/result/refresh with Relay's) lives in the crate's `account.rs`, as `app/oauth.py` did for it; move it to core when Facebook is ported. Settings are Python's, so config.json loads unchanged, including rule days saved from Monday, which are renumbered as they are read. The admin page, scripts, styles and permissions stay Python's.
Planning Center offers `plan.api` (`PlanApi`, `PlanServices` in `relay_core::caps`): service types, plans, Publishing channels and episodes, and the call that puts a video link on an episode's times. The YouTube module asks for it by name while Planning Center is on. Its answers are Planning Center's fixed sentences, never its reply.
The shared stream status entry gained `viewers`, and `StreamBoard::others_on_air(source)` (how often YouTube checks depends on other streams being on air, not itself).

## Tried and ruled out
Mocks for Google: the fake is an HTTP server on loopback, and the module is told to use plain HTTP only through `Tuning` (`Endpoints::plain`); the real endpoints are constants and `http://` is refused without it.

## Watch out
The audit entries written by the sign-in itself (`youtube.connect`, `youtube.signed_out`) go through `Host::record`, which takes no actor and no detail; the name of who pressed Connect is only in the account's `connected_by`.
`Host::record` is async and the account calls it from sync code, so the entry is written by a spawned task: a test that looks for it right after must wait for it (`until`).
A rule at a clock time that does not exist (the night clocks go forward) is made at 03:00; Python's `zoneinfo` made 03:30.
In the code: native/modules/youtube, native/modules/planning_center/src/publishing.rs, docs/rust-server.md "YouTube (#673)".
