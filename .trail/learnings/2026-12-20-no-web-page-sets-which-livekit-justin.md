---
title: No web page sets which livekit-server program Relay runs
author: Justin
date: 2026-12-20
branch: claude/intercom-find-homebrew-livekit
cost: { minutes: 10, tokens: 185887 }
id: l-5140db8b
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom/src/supervisor.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/tests/supervisor.rs
  - docs/rust-server.md
  - native/modules/intercom/src/settings.rs
  - app/modules/intercom/static/intercom.js
  - native/modules/intercom/src/routes.rs
  - tests/_live.py
---

## Decided
2026-12-19: a Mac finds the Homebrew install by itself, and the "not installed" message no longer sends people to a Settings field that never existed.
In the code: `supervisor::HOMEBREW`, `Supervisor::look_in`; `RELAY_LIVEKIT` or the `binary_path` setting still override.

## Tried and ruled out
A path field on the Intercom admin page: whoever can manage the intercom could then make the server run any program on it.

## Watch out
The module's tests must not pick up an installed livekit-server, so only a real start (no test key folder) looks in Homebrew. A LiveKit already running on the machine makes `tests/supervisor.rs` fail with a port in use.
