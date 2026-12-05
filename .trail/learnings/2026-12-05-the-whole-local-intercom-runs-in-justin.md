---
title: "The whole local intercom runs in the Rust server, and the remote intercom needs new core seams first"
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 18, tokens: 536437 }
id: l-29c4be66
scope: repo
status: active
replaces: l-bbf7778b
src: agent
touches:
  - native/modules/intercom/src/download.rs
  - native/modules/intercom/src/supervisor.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/tests/download.rs
  - native/modules/intercom/src/watchdog.rs
  - native/modules/intercom/src/live.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/store.rs
  - native/modules/intercom/src/routes.rs
  - native/modules/intercom/tests/watchdog.rs
---

## Decided
The Rust server has the local intercom in full: data, phone socket, rooms, signalling proxy, webhook, supervised LiveKit (downloaded where
LiveKit publishes a build), watchdog, live page and plan label. It stays behind its switch until the remote intercom is ported, so an install
that uses remote crew does not lose it.
LiveKit's download has its own network traffic class, because the media port may have no internet.

## Watch out
The remote intercom cannot be a part of the intercom crate (one crate per module, no module depends on another). It needs from core: a way
for another module to serve phones on the intercom's presence and arbiter, a password check for the remote sign-in (the authorizer has none),
and a way to call Relay's cloud (the client lives in the remote access module). With the Rust server owning the audio engine, the main-bus
feeds have to be linked from that engine.
Remote phones have not been tried against the Rust server.

In the code: native/modules/intercom (RELAY_RUST_INTERCOM, RELAY_LIVEKIT_NO_DOWNLOAD, intercom.download);
native/relay-core/src/access.rs (Authorizer); native/modules/remote_access/src/cloud.rs; app/modules/intercom_remote.
