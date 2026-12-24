---
title: "CI builds the server apart from the mock example, or every live test rebuilds it and times out"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 4, tokens: 177567 }
id: l-b1b99ceb
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/hosts.rs
  - tests/run_all.py
  - ".github/workflows/release.yml"
  - ".github/workflows/tests.yml"
  - tests/_live.py
  - native/relay-server/tests/properties.rs
---

## Decided
The test runner builds the mock example and the server in two cargo commands. Why: building them together turns on the example's dev-dependency features, so each test's own server build compiled everything again behind cargo's lock, past the per-file time limit. It looked like hanging live tests (a first batch on Linux and macOS, nearly all of them on Windows).

## Tried and ruled out
Building both in one command (the earlier fix for the example starving live tests): it still left the plain server unbuilt.

## Watch out
Cargo unifies features per invocation, so any pre-build for tests must match the command the tests run.

In the code: tests/run_all.py, tests/_live.py build_server; compare `cargo tree -e features` with and without dev edges.
