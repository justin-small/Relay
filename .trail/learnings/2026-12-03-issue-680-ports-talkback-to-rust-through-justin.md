---
title: "Issue 680 ports Talkback to Rust through a core transcription capability that opens a lane tap and a session of its own"
author: Justin
date: 2026-12-03
branch: sound-modules-rust
cost: { minutes: 40, tokens: 400000 }
id: l-680talkback
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/service.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/modcaps.rs
---

## Decided
Issue 680: Talkback is a crate (`native/modules/talkback`). A module may depend only on relay-core, so it reaches transcription through a new `core.transcription` capability (`TranscriptionCap`) that the server provides from the captions' backends and a `TapCapture` of its own per session; it is mounted only with `--rust-captions`. Its lines are offered as `talkback.lines` (`TalkbackLines`).
## Tried and ruled out
Depending on relay-captions from the module: `tests/test_rust_modules.py` allows only relay-core, relay-bus and relay-ndi. Letting the tap open on a bus that is off: the fake engine opens a lane tap anyway, so `open` checks `bus.running()` first to keep Python's "capture refused" answer.
## Watch out
A restart that is refused leaves it stopped (stop first, then start fails), as in Python, so a settings change that cannot restart answers 409 with it stopped. Python's `strip()[:40]` can leave a trailing space on a backend, so cleaning twice is not quite idempotent. In the code: native/modules/talkback, native/relay-server/tests/transcription.rs, tests/test_talkback_live.py, docs/rust-server.md "Talkback (#680)".
