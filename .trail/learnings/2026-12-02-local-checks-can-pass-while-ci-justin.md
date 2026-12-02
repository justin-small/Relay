---
title: "Local checks can pass while CI on main is red, because the laptop has extra packages and one test run hides the next failure"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 6, tokens: 48867 }
id: l-281b7e1f
scope: repo
status: active
src: agent
touches:
  - tests/_live.py
  - native/modules/audio_mixers/tests/routes.rs
---

## Decided
Live tests use the same HTTP client package CI installs. Stale page captures were re-rendered from their saved contexts rather than recapturing everything.

## Tried and ruled out
- Trusting a local green run: the local virtualenv also has the older client package, so live tests passed here and failed on every CI runner.
- Recapturing all pages for two stale ones: rewrites many unrelated files.

## Watch out
- cargo test stops at the first failing crate, so a stale capture hid behind a racy mixer test; use --no-fail-fast.
- A helper used only by macOS and Windows code fails clippy on Linux only.
- A mixer test that asserts "not connected" must talk to a desk that never answers.

In the code: tests/_live.py (httpx2), `gh run view <id> --log`, native/relay-server/tests/pages/, native/modules/audio_mixers/tests/routes.rs, netsock.rs index_of.
