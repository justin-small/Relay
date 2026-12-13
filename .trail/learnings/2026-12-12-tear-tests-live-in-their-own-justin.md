---
title: Tear tests live in their own Cargo workspace so the no-git-dependency rule for shipped code stays intact
author: Justin
date: 2026-12-12
branch: shared-http-client-910
cost: { minutes: 1, tokens: 3132 }
id: l-c9faab9f
scope: repo
status: active
src: agent
touches:
  - native/deny.toml
---

## Decided
Model and property tests written with tear (anomalyco/tear) sit in a top-level folder with its own workspace, lockfile and npm package, because its Rust crates are published only as a GitHub dependency.

## Tried and ruled out
Adding tear as a dev-dependency under the native workspace: ruled out because cargo-deny there denies unknown git sources, and loosening that policy for a test tool would weaken it for shipped code too.

## Watch out
The suite is not part of run_all or CI because nobody has asked for that and tear was only days old when added. When first written it failed on overlapping account requests (PIN tries, password reset against an own password or PIN change): those failed 20 of 20 seeds, so treat them as real findings, not flaky tests.

In the code: tear/run.sh runs everything; tear/Cargo.toml pins tag v0.3.1; native/deny.toml [sources].
