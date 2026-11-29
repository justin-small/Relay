---
title: "Issue 683 ports Crew to Rust in slices behind RELAY_RUST_CREW, with core gaining the caller, crew tabs and the plan's team members"
author: Justin
date: 2026-11-28
branch: rust-crew-683
cost: { minutes: 1, tokens: 3115 }
id: l-2dbb88f0
scope: repo
status: active
replaces: l-cdf50310
src: agent
touches:
  - native/relay-core/src/access.rs
  - docs/rust-server.md
---

## Decided
Issue 683 (port Crew to Rust), Justin chose core pieces first, then the module in slices. Core gained crew tabs, user pages, panel prefixes and geolocation pages on the module trait, teams, item and match_name on the directory, Authorizer::caller (the account behind a request), and team members, plan times and zone on the plan link. The crew crate (native/modules/crew) is registered only with RELAY_RUST_CREW until all of it is ported, because a half-ported module that owns /crew would 404 the routes still in Python.

## Tried and ruled out
Assuming core lacked a directory and a device list: the Rust server already has DirectoryStore and core devices, and the crew crate makes its own device part rows in SQL (for_part) because modules may not depend on relay-auth. Web push has no Rust signing crate in the lockfile (aes-gcm and hkdf are there, p256 is not), so it needs one chosen first.

## Watch out
A name cut to 24 characters can end in a space and cleaning it again trims it, as in Python, so crew's settings are not idempotent for such a name.
Accepting a Planning Center spelling renames the account, which only core's accounts can do: it needs a core capability, not SQL from the module.
In the code: native/modules/crew, native/relay-core/src/access.rs and caps.rs, docs/rust-server.md "Crew (#683)".
