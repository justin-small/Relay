---
title: "The whole local intercom runs in the Rust server, and the remote intercom needs new core seams first"
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 162, tokens: 3492430 }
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
Justin, 2026-12-04, issue 662: the limit went from 5 to 30, in both the Python and Rust servers. Five was too low: 10 or more people can sign in within 10 minutes of each other, and everyone on one network reaches Relay from one public address.
The bridge reads can_listen, listen_selected, can_talk and talk_selected as numbers, the same values Python gives (the database's own).
The server reloads the registry's copy of the settings when it refreshes its allowed host names. A module's own migration starts with BEGIN IMMEDIATE.

## Watch out
The remote intercom cannot be a part of the intercom crate (one crate per module, no module depends on another). It needs from core: a way
for another module to serve phones on the intercom's presence and arbiter, a password check for the remote sign-in (the authorizer has none),
and a way to call Relay's cloud (the client lives in the remote access module). With the Rust server owning the audio engine, the main-bus
feeds have to be linked from that engine.
Remote phones have not been tried against the Rust server.

In the code: native/modules/intercom (RELAY_RUST_INTERCOM, RELAY_LIVEKIT_NO_DOWNLOAD, intercom.download);
native/relay-core/src/access.rs (Authorizer); native/modules/remote_access/src/cloud.rs; app/modules/intercom_remote.
Right and wrong tries both count. Change the two servers together.

In the code: SIGN_INS_PER_WINDOW in app/modules/intercom_remote/routes.py and native/modules/intercom_remote/src/routes.rs.
A stand-in for a seam between modules must return the real shape. A call that only looks connected needs measuring: count received packets and levels on real phones.

In the code: phone_config in native/modules/intercom/src/devices.rs; `yes` in native/modules/intercom_remote/src/remote.rs.
Anything saved while running (by enrolling, for one) is invisible to a copy that is never reloaded.

In the code: `look` in native/relay-server/src/app.rs; `migrate` in native/modules/intercom_remote/src/store.rs.

## Tried and ruled out
Five per address (#278): a test run with three phones plus a retry was already refused. The limit is per client address (Cloudflare's header behind the tunnel), not per server.
Comparing them with JSON true: every remote phone then had no channel selected. Phones signed in, said audio was connected and sent packets, but received nothing, and the server logged no error. All tests passed, because the stand-in intercom returned booleans.
Trusting the in-memory settings copy: after enrolling, the tunnel's host name was refused with 421 until a restart. A plain transaction for the migration: it failed with "database is locked" while another module was writing at start-up.
