---
title: "Issue 679 ports Signal map to Rust as a crate that reads Dante, UniFi and the desks only by the names they offer"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 5, tokens: 183060 }
id: l-9659e22c
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
---

## Decided
Issue 679: Signal map is a crate (`native/modules/signalmap`) with nothing new in core. It reads `dante.routing`, `gear.unifi`, `patch.audio_mixers` and `core.interfaces` at the moment of need, so it works with any of them off. It is mounted always, like Dante (it needs only the database). The table is Python's own migration, `include_str!`ed under the namespace `signalmap`, so an existing relay.db loads unchanged.
## Tried and ruled out
Adding a capability for it: all four seams already existed. Using core's `squeeze` for Python's `split()`: it differs on `\x1c`..`\x1f`, so the property test discards control characters.
## Watch out
Python's `splitlines()` and `strip()` break on more characters than Rust's (`\r`, `\x0b`, `\x0c`, `\x1c`..`\x1e`, `\x85`, ` `); `patch.rs` keeps both so the same text gives the same rows. UniFi's Rust `GearFeed` answers `{"devices": [...]}` where Python's gave `{"list": fn}`. In the code: native/modules/signalmap/src/patch.rs, tests/test_signalmap_live.py, docs/rust-server.md "Signal map (#679)".
