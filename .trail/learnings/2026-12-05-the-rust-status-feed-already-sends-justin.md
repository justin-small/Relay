---
title: "The Rust status feed already sends the room's sound meters, so check a listed port gap against the code before building it"
author: Justin
date: 2026-12-05
branch: 779-status-feed-sound-meters
cost: { minutes: 5, tokens: 136160 }
id: l-e01a0a6c
scope: repo
status: active
src: agent
touches:
  - native/relay-server/tests/captions.rs
  - docs/rust-server.md
  - native/relay-server/src/captions.rs
  - native/relay-audio/src/metering.rs
  - native/relay-server/src/web/status.rs
  - native/relay-server/src/app.rs
  - app/metering.py
  - native/relay-audio/tests/audio.rs
---

## Decided
Issue 779 asked for the meters, but they had landed earlier in the captions port (#731); the issue and the design doc's gap line were stale. The fix was a fuller test and the doc line, with no server change.

## Tried and ruled out
Writing a new implementation: the existing one matches the app's public meter block (compared by reading both, not run side by side).

## Watch out
A "not implemented yet" line in the port doc, or an issue cut from it, may be out of date. The meters exist only when the server also owns the audio engine.

In the code: `CaptionsShow::sound` in native/relay-server/src/captions.rs, `Metering::public` in native/relay-audio/src/metering.rs, test `the_status_feed_carries_the_rooms_meters_only_when_asked`; needs `--rust-audio` with `--rust-captions`.
