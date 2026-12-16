---
title: Facebook sign-in existed only in the Python server and was not carried into the Rust one
author: Justin
date: 2026-12-14
branch: main
cost: { minutes: 1, tokens: 926 }
id: l-a133a875
scope: repo
status: active
src: agent
touches:
  - native/modules/youtube/src/account.rs
---

## Decided
Treat Facebook connect and live status as still to be built, even though an earlier pull request reported a working Facebook sign-in. Found while auditing open issues.

## Tried and ruled out
Reading merged pull requests alone suggests the sign-in half is done; it was Python code, and a search of the Rust server finds no mention of Facebook.

## Watch out
Before closing any older issue as done, check that the feature survived the removal of the Python server.

In the code: the shared sign-in now lives in `native/modules/youtube/src/account.rs`. Added in #449 (issues #304, #252), Python removed in #829 (commit 7eb07e4). `trail grep "[Ff]acebook|FACEBOOK" --in native` returned nothing.
