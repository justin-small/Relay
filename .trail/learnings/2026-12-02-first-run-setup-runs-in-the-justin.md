---
title: "First-run setup runs in the Rust server, and a module with no switch is on only if it was already set up, as in Python"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 11, tokens: 516362 }
id: l-50757f32
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/registry.rs
---

## Decided
Issue 768: the Rust server draws the first-run form, makes the Owner and imports a Docker install. The switch rule for a Rust-only install is Python's own: each module says whether it was already set up, and the server writes every missing switch before serving and again after an import. Before serving it also makes the config file from the packaged example, as the Python launcher does.

## Tried and ruled out
- Leaving every switch off on a Rust-only install: an imported Docker install would lose the integrations it used.
- Reading the admin token from the raw config file: it is sealed on disk, so it has to be read through the settings store.
- The issue also names an API import route; the Python app has no such route, so none was added.

## Watch out
- A new module whose integration can predate its switch must say so in `configured`, or an upgrade leaves it off.
- Account tests must hand the accounts a file-backed key store, or they write to the real Keychain.
- The core config object caches the file; reload it after another writer (settings store, import) has saved.

In the code: native/relay-server/src/accounts/setup.rs, native/relay-core/src/registry.rs (write_missing_switches), native/relay-config/src/importdocker.rs, `Accounts::set_settings` in tests/accounts.rs.
