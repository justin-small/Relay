---
title: "Intercom's phone socket and rooms are tested against a stand-in media server, and loopback is never held to a network port"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 15, tokens: 311727 }
id: l-322fa9e8
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/Cargo.lock
  - native/modules/intercom/Cargo.toml
  - native/modules/intercom/src/arbiter.rs
  - native/modules/intercom/src/devices.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/src/livekit.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/rooms.rs
  - native/modules/intercom/src/routes.rs
---

## Decided
Phone socket, talk leases and rooms are tested with a stand-in LiveKit room service that checks every call's signed token, plus a websocket client over TCP. Traffic to 127.0.0.1 is exempt from route requirements and pinning, because no network port carries it.

## Tried and ruled out
Letting the module's own background loops talk to the stand-in while a test drives a separate `Rooms`: the module's reconcile undid the test's arming. Tests that drive their own `Rooms` give the module a dead port (`with_fake`); tests of the whole module use `with_live_fake`.

## Watch out
A socket closed for rate limiting dropped the "Too many requests" text queued behind the close; `run` now flushes queued text before closing.
In the code: native/relay-server/src/net/netsock.rs, native/modules/intercom/tests/common/mod.rs, src/presence.rs.
