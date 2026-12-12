---
title: "Only listed text types are compressed, and pages are not"
author: Justin
date: 2026-12-12
branch: perf/917-queries-compression
cost: { minutes: 17, tokens: 299429 }
id: l-81809cf2
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/network_routes.rs
  - native/modules/crew/src/store.rs
  - native/modules/crew/src/routes.rs
  - native/modules/unifi/src/history.rs
  - native/relay-captions/src/recorder.rs
  - native/modules/unifi/src/routes.rs
  - native/modules/signage/src/takeover.rs
  - native/relay-show/src/screens.rs
  - native/relay-server/src/show.rs
  - native/relay-server/src/gate.rs
---

## Decided
Responses are compressed from a list of types (scripts, styles, SVG, JSON, plain text) over 1 KB, outermost on every listener. A list of what to compress, so that a stream, picture or download added later goes out as written. HTML pages are left out: they carry tokens beside echoed input, and the request layer reads them to build the security policy.

Reading the signal path or the cable list no longer records gear first; the server's five-second round does that, so a newly enabled module's gear can take a few seconds to show.

## Tried and ruled out
Excluding only event streams and images (the library's default predicate): anything else streamed would be compressed and held back.

## Watch out
Mutation testing from a copy of the workspace fails to build because the accounts crate includes files from outside it; it has to run in place, which edits the real source until it finishes.

In the code: native/relay-server/src/net/serve.rs (`compressible`), network_routes.rs (`SYNC_EVERY`), `cargo mutants --in-place`.
