---
title: "The Rust intercom runs LiveKit itself but does not download it, and the remote intercom bridge is still only in Python"
author: Justin
date: 2026-12-04
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 14, tokens: 282809 }
id: l-bbf7778b
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom/src/jwt.rs
  - native/modules/intercom/src/webhook.rs
  - native/modules/intercom/src/rtcproxy.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/rooms.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/src/routes.rs
  - native/modules/intercom/Cargo.toml
  - native/modules/intercom/tests/signal.rs
  - native/modules/intercom/src/supervisor.rs
---

## Decided
Issue 662, 2026-12-03: the third and fourth slices (signalling proxy, signed webhook, supervised livekit-server) are in the Rust intercom. The server was checked against a real livekit-server on the Mac (it comes up and takes a room call); no phone has joined it. Modules cannot list network interfaces, so core's router now answers "this computer's first LAN address" for LiveKit to advertise.

## Tried and ruled out
Porting the LiveKit download in the same slice: it needs archive crates the workspace does not have, so the server uses an existing binary and says "missing" otherwise.
Testing the three Tailscale PCs as remote phones now: remote phones go through the remote bridge and the tunnel, and the bridge is not ported, so they could only test the Python app.

## Watch out
Still only in Python: watchdog cards, live page, plan label, the whole remote bridge. On Windows nothing ties LiveKit to a job object yet.
In the code: native/modules/intercom/src/{supervisor,rtcproxy,webhook}.rs; the real-server test is ignored by default in tests/supervisor.rs (set RELAY_LIVEKIT).
