---
title: "Issue 677 ports Wireless mics to Rust as a crate that reads positions and the rundown by name and keeps Python's setting rules"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 6, tokens: 229547 }
id: l-4da9be76
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
---

## Decided
Issue 677: Wireless mics is a crate (`native/modules/wireless_mics`) with nothing new in core. It reads `core.directory` (positions, by ref) and `plan.rundown_now` (who is scheduled) at the moment of need, so it works with Planning Center off. It is mounted always, like Dante and Signal map. Settings stay under `wireless_mics` in config.json unchanged. It hears `directory.changed` to keep saved position names current: the listener is registered in `start` and withdrawn in `stop`.
## Tried and ruled out
Calling `Directory::item` without `refresh()` first in the routes: the cache is only current after a refresh, so the routes await it before they read or validate a position.
## Watch out
Python's `split()`, `strip()` and `isdigit()` differ from Rust's on `\x1c`..`\x1f` (and `\x0b`), and a received byte past 127 becomes one U+FFFD; `shure.rs` and `settings.rs` keep Python's rules so the same message or setting reads the same. A `receivers`, `manual` or `assign` of the wrong type was a 500 in Python and is the field's 400 in Rust. In the code: native/modules/wireless_mics/src/shure.rs, tests/test_wireless_mics_live.py, docs/rust-server.md "Wireless mics (#677)".
