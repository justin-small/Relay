---
title: "A new database applies every core migration, so the Rust server can run with no Python"
author: Justin
date: 2026-12-05
branch: rust-desktop-664
cost: { minutes: 1, tokens: 5522 }
id: l-775c35eb
scope: repo
status: active
replaces: l-41618d61
src: agent
touches:
  - native/relay-auth/src/db.rs
  - native/relay-auth/schema.sql
  - docs/rust-server.md
---

## Decided
With the server running inside the desktop app and as a Linux service (issue 664), nothing else creates the tables. A new database gets the auth schema and then the other core migrations; an existing one gets whichever it has not recorded. This replaces "the Rust server never replays the Python migrations". The rest still holds: Rust owns sign-in, tokens, devices and the audit log, and new hashes are argon2id.

## Tried and ruled out
Applying migrations by hand in tests: they hid that a fresh install had no tables.

## Watch out
Python cannot read argon2id hashes, so an account made or reset by the Rust server cannot sign in to the Python one. A compatibility test must check the database row, not call the Python sign-in.

In the code: native/relay-auth/src/db.rs (MIGRATIONS, prepare), tests/test_rust_cutover.py.
