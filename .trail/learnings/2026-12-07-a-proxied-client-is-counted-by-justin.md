---
title: "A proxied client is counted by the last forwarded address, because the tunnel adds its own after whatever the client sent"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 21, tokens: 255052 }
id: l-f8dcacaf
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - app/modules/talkback/static/talkback.js
  - native/modules/talkback/src/feed.rs
  - native/relay-core/src/access.rs
  - native/modules/talkback/src/viewer.rs
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/src/accounts/request.rs
  - native/relay-server/tests/hardening.rs
  - native/relay-server/tests/accounts.rs
---

## Decided
Issue 880. For a request from a proxy on this computer, every limit and lock-out (talkback PIN, request limits, sign-in) takes the last X-Forwarded-For address through one function in core. Cloudflare appends the connecting address to a header the client sent, so the first value is the client's choice. This replaces the earlier "first address" rule from the hardening work.

## Tried and ruled out
Reading CF-Connecting-IP: behind a reverse proxy that is not Cloudflare, a client could send it and it would pass through.

## Watch out
With two proxies in a row (a CDN in front of a local reverse proxy) the last value is the outer proxy, so its clients share one allowance. Checked against Cloudflare's header docs, not against a live tunnel.
In the code: relay_core::access::client_ip. In tests/test_browser.py, adding accounts or requests to the shared server's early sections broke the later preferences section; put such checks on the crew section's own server.
