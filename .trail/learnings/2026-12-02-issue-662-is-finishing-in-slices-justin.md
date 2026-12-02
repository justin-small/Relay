---
title: "Issue 662 is finishing in slices: remote_access landed, intercom's data and routes next, then the phone socket and LiveKit, then intercom_remote"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 8, tokens: 230376 }
id: l-5c5f3347
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/Cargo.lock
  - native/modules/wireless_mics/Cargo.toml
  - native/modules/wireless_mics/src/lib.rs
  - native/modules/wireless_mics/src/routes.rs
  - native/modules/wireless_mics/src/service.rs
  - native/modules/wireless_mics/src/settings.rs
  - native/modules/wireless_mics/src/shure.rs
  - native/modules/wireless_mics/src/web.rs
  - native/modules/wireless_mics/tests/admin_page.rs
---

## Decided
Issue 662 (2026-12-02, no real test hardware): remote_access is already on main (#704). The intercom is ported in slices, each behind a Rust-only gate so an install that has run Python keeps the whole module in the app. Slice 1 is `native/modules/intercom` (channels, members, choices, label, log, phones and credentials, settings), mounted only with RELAY_RUST_INTERCOM. No device check was done; tests are the Rust module tests only.

## Tried and ruled out
- Porting all ~6500 lines of intercom and intercom_remote in one go: the phone socket, the LiveKit supervisor and signalling proxy, the watchdog and the bus-linked mixer are each a slice of their own, and none can be checked without a phone and a media server.
- Pruning the log in a test through a started module: the module prunes in the background at start and races the rows the test inserts; the test uses a database of its own.

## Watch out
Still in Python: the /intercom/ws phone socket and presence, talk leases, livekit.py (supervised livekit-server), rtcproxy, webhook, the watchdog, the live page and the plan label. A phone's status reads "Idle" in the Rust routes until presence is ported. intercom_remote links to the Python audio bus and is untouched.

In the code: native/modules/intercom, native/relay-server/src/modules.rs, docs/rust-server.md ("Intercom (#662, in slices)").
