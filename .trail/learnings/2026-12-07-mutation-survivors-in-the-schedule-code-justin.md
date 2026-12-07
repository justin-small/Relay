---
title: "Mutation survivors in the schedule code are mostly masked by its own check, and a crashed stress run leaves a server holding the ports"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 55, tokens: 292528 }
id: l-d735ea19
scope: repo
status: active
src: agent
touches:
  - docs/stress-testing.md
  - native/relay-core/tests/caps_defaults.rs
  - native/relay-core/tests/schedules_edges.rs
  - tools/stress.py
  - ".github/workflows/security.yml"
  - ".github/workflows/tests.yml"
  - native/relay-core/src/schedules.rs
  - docs/rust-server.md
  - native/relay-core/tests/schedules.rs
  - native/relay-core/src/access.rs
---

## Decided
Judge a surviving mutant in relay-core's schedule code before writing a test for it. The wall-clock to UTC conversion is verified by `localize` (it converts back and compares, then falls back to the plain offset), so a wrong sign or boundary inside `utc_of_wall` or `wall_of_utc` still gives the right answer: those survivors are harmless. Real gaps were the zone table, both daylight-saving changes to the minute, `is_open_local`, the refusal sentences and the validation rules.
Re-check new tests with `cargo mutants -p relay-core --test-package relay-core -f <file>`: testing only core is enough to prove a mutant caught (the server's tests are needed only to prove one missed).

## Tried and ruled out
Running every mutant of relay-core in one go: 1,228 mutants, only 214 done in about an hour, with disk use rising about 15 GB an hour. Per-file runs are the practical size.

## Watch out
If `tools/stress.py` crashes before `Server.__exit__` kills the server, the `relay-server` it started keeps ports 18080 and 18443, and the next run fails with "first-run setup refused (403)". Kill that process and wait for it to exit before rerunning.
After a clean of the debug profile is needed when `target/debug` was built through a cache wrapper: stable clippy then rejects the crates ("compiled by an incompatible version of rustc").

In the code:
- `native/relay-core/tests/schedules_edges.rs`, `native/relay-core/tests/caps_defaults.rs`
- `native/relay-core/src/schedules.rs` (`localize`, `utc_of_wall`)
