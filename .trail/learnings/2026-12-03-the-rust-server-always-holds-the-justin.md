---
title: "The Rust server always holds the camera tally, even with the app behind it, while alerts events stay behind the show switch"
author: Justin
date: 2026-12-03
branch: main
cost: { minutes: 5, tokens: 195582 }
id: l-b51ce5f1
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
---

## Decided
Issue 754: the tally was split from alerts and panels. The Rust server provides it and answers the camera screens' feed with no switch, and Tally Arbiter is always mounted. This is safe behind the app because every module that publishes tally (ATEM, OBS, Tally Arbiter) is already in Rust. This replaces the earlier choice to gate both on the show switch.

## Tried and ruled out
Making the app's Tally Arbiter module stand down behind the server, as Crew's pager does: the app still answers module health in the default setup, so a stopped listener would read as not connected. It stays running, like the app's copies of the other ported modules, so Tally Arbiter sees two listener clients until the app is removed.

## Watch out
Camera names taken from a video channel are lost on the tally screens until core channels are in Rust (issue 753).
In the code: native/relay-server/src/{tally,app,modules}.rs, tests/tallyfeed.rs, docs/rust-server.md "Tally Arbiter (#672)".
