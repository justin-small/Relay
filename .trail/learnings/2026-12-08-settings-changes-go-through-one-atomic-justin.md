---
title: "Settings changes go through one atomic update, and hand edits to the config file show within a quarter second"
author: Justin
date: 2026-12-08
branch: settings-one-store-909
cost: { minutes: 22, tokens: 459236 }
id: l-3a946e53
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/config.rs
  - native/relay-core/src/store.rs
  - native/relay-core/src/module.rs
  - native/relay-config/src/settings.rs
  - native/relay-config/src/importdocker.rs
  - native/relay-server/src/upgrade.rs
  - native/relay-server/src/modulehost.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/launch.rs
---

## Decided
- One settings store is made at start and shared. Any change that depends on what is already saved goes through an atomic update, never read, await, save. Why: separate stores and stale snapshots silently undid other people's saves (issue 909).
- Every writer of the same file takes one per-path lock and its own temp file, so the plain core store and the sealed store cannot clobber each other.
- Reads share a snapshot. Writes from this process show at once; a hand edit on disk shows within 250 ms.
- Found while merging a pending README rewrite (PR 922): it dropped the per-module sections, and the full local suite still passed. The links are not yet repointed.

## Tried and ruled out
- Making update a required method on the settings store trait: dozens of test stores would need it. It has a read-then-replace default and real stores override it.

## Watch out
- The update closure runs with the store locked: reading or saving settings inside it deadlocks, and it cannot await. Gather what you need first, then recheck inside.

In the code: `Host::update_settings`, `Settings::update`, `FileGuard`, `temp_path`, `LOOK_EVERY`.
- Before removing or renaming a README heading, search the module manifests for its anchor. A dead anchor just opens the top of the page, so nobody sees an error.

In the code: the `guide` field of `MANIFEST` in `native/modules/talkback/src/lib.rs` and the other `native/modules/signage/src/lib.rs`-style manifests, pointing into `README.md`. The old sections are in git history before commit a5061fd.
