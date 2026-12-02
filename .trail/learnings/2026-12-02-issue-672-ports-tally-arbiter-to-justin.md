---
title: "Issue 672 ports Tally Arbiter to Rust, with the Rust show holding the tally and serving its feed"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 11, tokens: 325357 }
id: l-8de046bb
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
---

## Decided
Issue 672: Tally Arbiter is a crate that joins the server as a Socket.IO listener and publishes into `core.tally`. The Rust server now holds the shared tally and answers `/stream?stream=tally`, but only under `--rust-show`; the module is mounted only then, so the app's own module is not doubled. Core also gained `Module::test`/`has_test`, `Module::network_changed` (the server compares each running module's route at every look) and `Health::owned`, so a health sentence can carry a count.

## Tried and ruled out
A separate tally flag: rust-show already gates alert events, so one flag keeps the Rust show whole. Porting a camera's `channel` link: Rust core has no channels, so a camera keeps its source's name.

## Watch out
Changing `Health::detail` to a `Cow` breaks tests that compare it to a `&str`; compare `.detail.as_ref()`. A module's `test` route is served by the registry only when `has_test` is true, otherwise the app's route answers for it.
In the code: native/modules/tally_arbiter, native/relay-show/src/tally.rs, native/relay-core/src/{module,registry}.rs, relay-server/src/{app,show,modules}.rs, docs/rust-server.md "Tally Arbiter (#672)".
