---
title: "Falling throughput under stress was the Python load generator, and the one real server cost was listing sound cards on every request"
author: Justin
date: 2026-12-05
branch: fix-784-device-listing
cost: { minutes: 22, tokens: 216722 }
id: l-be0714be
scope: repo
status: active
src: agent
touches:
  - native/relay-audio/src/fresh.rs
  - native/relay-audio/tests/fresh.rs
  - native/relay-audio/src/bus.rs
  - native/relay-server/src/audio/mod.rs
  - native/relay-server/src/system_routes.rs
  - native/relay-audio/src/lib.rs
  - tools/stress.py
  - native/relay-server/src/net/serve.rs
  - native/relay-config/src/settings.rs
  - native/relay-auth/src/sessions.rs
---

## Decided
Issue 784: Relay's Rust server was not the limit. The stress tool's single Python process and shared connection pool topped out near 500 requests a second and added the latency it reported. The tool now spreads workers over several processes with their own clients. The sound card list is read off the runtime and shared for 2 seconds.

In the code: tools/stress.py `_http_workers`; native/relay-audio/src/fresh.rs; `AudioBus::devices`.

## Tried and ruled out
Looking for a std mutex or blocked tokio workers as the cause of slow static files: a C load generator (ab) got 20,000 to 40,000 requests a second with p99 under 25 ms at 200 concurrent. The tell was that the single canary request stayed fast while the workers saw hundreds of ms on the same route.

## Watch out
With Python still behind the server, /api/admin/state and /api/admin/modules are bounded by Python (about 1,500 to 3,000 a second), so their tails are not Rust's.
A release build can fail in webrtc-sys with "Failed to create scratch_path"; setting LK_CUSTOM_WEBRTC to the WebRTC copy already under native/target/debug/build/scratch gets past it.
