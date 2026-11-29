---
title: "Live caption checks run from a git-ignored vercel-test.env, and a zero start time counts as missing in exports"
author: Justin
date: 2026-11-28
branch: main
cost: { minutes: 26, tokens: 145994 }
id: l-eb2f26ce
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/tests/exporting_mutants.rs
  - native/relay-captions/tests/live.rs
  - native/relay-captions/tests/session.rs
  - native/relay-captions/tests/transcript_mutants.rs
  - vercel-test.env
  - native/relay-captions/src/exporting.rs
---

## Decided
Justin, 2026-11-28, issue 725: the Rust captions engine is checked against the live Vercel AI Gateway by an env-gated test that skips without a key, so CI stays offline. The key lives in a git-ignored vercel-test.env at the repo root, which Justin fills in himself.

## Tried and ruled out
Calling a mutant equivalent without proving it: two "equivalent" calls were wrong once a test reached them (the nearest-source tie, and fail() keeping an earlier non-fatal API error).

## Watch out
- A row whose t0 is 0.0 is treated as having no start, so its span starts at t1. A test of ties or distances needs nonzero start times.
- cargo mutants exits 3 when mutants are missed; that is a result, not a failure of the run.
- Starting a connection clears the session's error, so fail() only sees an earlier error that the API sent in the same connection.
- The OpenAI gpt-live-transcribe run was never made for 725 (no OpenAI key).

In the code: native/relay-captions/tests/live.rs (run with `set -a; . ./vercel-test.env; set +a`, LIVE_PCM = raw 24 kHz mono s16le), tests/transcript_mutants.rs, tests/exporting_mutants.rs.
