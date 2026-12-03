---
title: "Mark and space parity are set by Relay itself after the serial library opens the port, on Linux and Windows only"
author: Justin
date: 2026-12-03
branch: main
cost: { minutes: 16, tokens: 85551 }
id: l-a97b069c
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/Cargo.lock
  - native/Cargo.toml
  - native/modules/alert_events/src/lib.rs
  - native/modules/audio_mixers/src/board.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/audio_mixers/tests/desks.rs
  - native/modules/audio_mixers/tests/routes.rs
  - native/modules/blackmagic/src/lib.rs
  - native/modules/crew/src/lib.rs
---

## Decided
Justin, 2026-12-02, issue 767: implement mark and space parity rather than leave it as a difference from the app. The Rust serial library offers only none, odd and even, so the port opens with no parity and Relay then sets the parity bit itself. macOS refuses it, as the app's Python library does.
On Linux a second handle sets the flag, which needs no unsafe code. On Windows it needs unsafe calls on the library's own handle.

## Tried and ruled out
Opening the second Linux handle after the library has the port: the library takes it for itself, so it has to be opened first.

## Watch out
Never run on real Linux or Windows serial hardware. A Linux pseudo-terminal is expected to drop parity settings, so it would not prove the flag took.
The Windows code can be compiled and linted from a Mac in a throwaway crate; the whole crate cannot, because a dependency needs a C cross compiler.
In the code: native/relay-links/src/parity.rs.
