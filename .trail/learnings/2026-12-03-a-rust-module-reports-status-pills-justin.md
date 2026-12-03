---
title: "A Rust module reports status, pills and health through the trait, and ending a phone calls each module's revoke first"
author: Justin
date: 2026-12-03
branch: rust-module-parity
cost: { minutes: 11, tokens: 323877 }
id: l-16389c7a
scope: repo
status: active
src: agent
---

## Decided
- Rust modules now match Python for connection tests, port-change reactions, health sentences, status and pills. Status and pills are asked only of running modules and laid over what the app reports, because the app's copies of ported modules are idle.
- The unplugged-port warning is added by the registry to every module's health, so no module writes it. Port names come from relay.db, kept in memory so a port is still named with the database down.
- Forgetting a phone checks whose it is first, then ends every module's part, then deletes the device, so nobody ends another person's.
- Booth-off and "No sound?" read the Rust caption engine even with the app behind, because the app's engine is not the one capturing then.

## Tried and ruled out
- A server test that builds the integration modules to check their connection tests: only the server program may name a module crate, so each module tests its own.

## Watch out
- The intercom's health, test, port restart and pills still wait for its media server and live page.

In the code: Module::status/pills, Registry::health_of, Router::problem, netroute::remember_names, DevicePart::revoke, AppOutside.
