---
title: "Outbound HTTP is one shared pooled client, and a request is only sent again when it never left this computer"
author: Justin
date: 2026-12-12
branch: shared-http-client-910
cost: { minutes: 22, tokens: 365281 }
id: l-4cd7af84
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/http.rs
  - native/relay-core/src/net.rs
  - native/relay-core/src/lib.rs
  - native/relay-core/Cargo.toml
  - native/relay-server/src/app.rs
  - native/relay-captions/src/net.rs
  - native/modules/alert_events/src/http.rs
  - native/modules/intercom/src/livekit.rs
  - native/relay-core/tests/http.rs
  - docs/modules.md
---

## Decided
Issue 910. Every module's HTTP and HTTPS goes through one client on the routed network handle, with connections kept per traffic class. A request that fails on a kept connection is sent again only if it was never written, unless the caller marks it safe to repeat, because ProPresenter triggers things with GET. The server drops all kept connections on any change of ports or routes, not only for running modules, since captions are not a module.
The lockfile change merged with issue 933 pulled in two versions of the LiveKit protocol crate and the server no longer built. The lockfile was put back to the previous LiveKit and rustls versions, with only the new dependencies added.

## Tried and ruled out
Telling each module's client to drop its own connections on a network change: it misses the translation class.

## Watch out
Signage web link checks still dial for themselves, because they connect to an address they validated first. Keep-alive has only been tried against test servers, not real ProPresenter, UniFi or Planning Center.

In the code: native/relay-core/src/http.rs, tell_modules in native/relay-server/src/app.rs.
Commits marked to skip CI can carry this onto main unnoticed. A newer rustls in the same update also turned a deprecation warning into a lint failure.

In the code: native/Cargo.lock; good set is livekit-rpc 0.4.1, livekit-signaling 0.4.0, rustls 0.23.46.
