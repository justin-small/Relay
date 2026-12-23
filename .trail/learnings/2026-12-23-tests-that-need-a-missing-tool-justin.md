---
title: "Tests that need a missing tool fail in CI, and the stricter test checks keep what they already found"
author: Justin
date: 2026-12-23
branch: fix/test-findings
cost: { minutes: 82, tokens: 1171879 }
id: l-1083904d
scope: repo
status: active
src: agent
touches:
  - tests/_harness.py
  - tests/test_harness.py
  - tests/test_bus_only.py
  - tests/test_rust_modules.py
  - tests/test_style_contract.py
  - tests/test_ui_contract.py
  - native/modules/ndi/src/render.rs
  - tests/style_contract_baseline.txt
  - native/modules/ndi/tests/loopback.rs
  - native/modules/ndi/tests/render.rs
---

## Decided
While closing the audit's test-coverage findings: a test that returns early because a tool is missing now fails when CI says that tool is required, because Rust has no run-time skip and early returns were counted as passes. When a ratchet check was widened, the uses it newly found were added to its baseline by hand, because rebaselining refuses any rise. A tag runs the whole pull request test workflow before publishing, because main often skips CI.
While closing the audit's test findings: the settings store that can refuse a write or hold a read, the permission recorder and the alert board live in core behind a feature that only dev-dependencies switch on.
In the code: native/relay-core/src/testkit.rs, feature `testkit`.
The server's quiet-stream heartbeat to a signage player is a named event, not a comment. The player treats 45 seconds with neither a state nor a heartbeat as a dead stream, opens a new one, and stops reporting what it is playing until it hears something. That makes the admin's "online" follow the stream with no server state added.

## Tried and ruled out
Requiring the NDI runtime in CI: no job installs it, so NDI loopback tests still skip. Waiting for network idle before checking a module page in the browser test: the panel polls, so it never goes idle and times out.
A separate dev-only crate: the module contract test lets a module depend on only a few Relay crates.
Joining two saves on one task to show a lost update: the held read blocks the thread, so they run one after the other and the test proves nothing.
A comment keepalive cannot work: the browser's EventSource never shows comments to the page, so silence cannot be told from a quiet screen. Counting open streams on the server was not needed, and a half-open connection can stay open on the server side.

## Watch out
Opening every module's pages with all modules on found real page errors that no other test saw (reads made with nothing set up, and a read the viewer role may not make).

In the code: RELAY_REQUIRE_TOOLS in .github/workflows/tests.yml; tests/test_browser.py; tests/honest_tests_baseline.txt; tests/style_contract_baseline.txt.
When the handler serialises saves with a lock, every read by the first request waits out the whole pause alone, so one round is enough and a loop can pass the test time limit.
The heartbeat interval must stay well under the player's silence limit. Panels have their own stream and are unaffected.

In the code: `public_events` in native/modules/signage/src/routes.rs (`event: ping`), `follow` and `QUIET_MS` in app/modules/signage/static/player.js (CREW-16).
