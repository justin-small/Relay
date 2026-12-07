---
title: "Talkback line ids restart with the server, so a reconnecting client sends the epoch it last saw and is told to start over when it differs"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 9, tokens: 165845 }
id: l-de943b4a
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/ring.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/talkback/tests/properties.rs
  - native/modules/talkback/tests/talkback.rs
  - docs/rust-server.md
  - native/modules/talkback/Cargo.toml
  - native/modules/talkback/src/settings.rs
  - app/modules/talkback/templates/talkback.html
---

## Decided
Issue 844: line ids are not persisted. They start at 1 each run and the server names each run with an epoch. A reconnect asks `?since=<id>&epoch=<epoch>`; a different epoch, or a since ahead of the newest line, answers `reset: true` with the whole ring. Lines that left the ring are reported as `lost`. #95's Last-Event-ID replay should reuse the same ids and epoch.
Issues 845 and 847. The caption blocklist is not applied to Talkback lines: private crew talk, the crew sees what was said, and the module (relay-core only) cannot reach the list. A surface for people outside the crew (viewer, #97) filters at its own edge. A settings change while running opens the new session before closing the old one; if the plan or open is refused the old session and old settings stay and the answer is 409 (settings that cannot run are not saved).

## Tried and ruled out
Saving the last id to disk so ids survive a restart: a restart also empties the ring, so there is nothing to replay and the saved id would only hide the gap.
relay_core::text fold/plain to clean the backend id (#846): fold collapses inner whitespace and plain keeps only ASCII letters and digits, so stored values would change. Plain trim, lowercase, cut to 40, trim again is idempotent.

## Watch out
Clippy's unwrap_used failure was in the new test helper (tests/properties.rs), not ring.rs: tests in this crate use expect with a reason. A mutant on an empty ring's "first kept id" was equivalent behaviour; it was removed by using 0 there instead of last + 1.
In the code: native/modules/talkback/src/ring.rs (Ring::since), src/service.rs (epoch, snapshot_since), docs/rust-server.md (Reconnect catch-up).
RELAY_RECORD_PAGES=1 writes the page captures as one line; reformat the two admin.html JSON files with indent 1 so the diff is only the changed html line. Old-session text after a swap is dropped by a generation number, and the new session's text sent before the swap is dropped too.
In the code: native/modules/talkback/src/service.rs (restart, open_session), src/routes.rs (admin_settings), src/settings.rs (clean_backend), docs/rust-server.md (Talkback).
