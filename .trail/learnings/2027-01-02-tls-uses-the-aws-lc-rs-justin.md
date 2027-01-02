---
title: "TLS uses the aws-lc-rs crypto provider, and LiveKit and rustls are no longer held back in dependency refreshes"
author: Justin
date: 2027-01-02
branch: chore/issue-1293-livekit-rustls
cost: { minutes: 30, tokens: 204728 }
id: l-49a2d9c3
scope: repo
status: active
replaces: l-55c3dfdf
src: agent
touches:
  - native/relay-server/src/net/tls.rs
  - native/relay-server/src/spare/link.rs
  - native/relay-core/src/http.rs
  - native/relay-helper/src/tls.rs
  - native/modules/unifi/src/controller.rs
  - native/relay-links/src/mqtt.rs
  - native/relay-server/src/main.rs
  - native/relay-server/examples/relay-mock/main.rs
  - native/relay-server/tests/listeners.rs
  - native/modules/unifi/tests/fake/mod.rs
---

## Decided
Issue 1293 (2027-01-02): every TLS connection uses aws-lc-rs instead of ring, in the server, helper and desktop app. The camera library already compiled aws-lc-rs into the server and desktop app, so the old reason for staying on ring (a C build) no longer held. The LiveKit crates move together.
## Tried and ruled out
Updating only some LiveKit crates: that is what gave two protocol crates in December. Moving the livekit requirement itself keeps one copy.
Silencing the deprecation warning: the desktop app did that; removed.
## Watch out
LiveKit's HTTP client still switches on rustls's ring feature, so both providers are compiled in and rustls cannot pick one by itself. Each program must install the provider first thing, and configs must name it.
Certificate keys saved by the ring build load in the new one and the other way round (checked both ways), so updates and rollbacks keep the key that phones and panels pin.
Not tried: the 10.1 inch panel, phones, Windows, and the Cloudflare side of the remote intercom.
In the code: rustls::crypto::aws_lc_rs::default_provider(); livekit 0.15, rustls 0.23.49; the tear workspace lockfile follows native's.
