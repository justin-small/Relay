---
title: "The panel's rate-limit lockout was mostly the NDI page asking twenty times a second, and signed-in Owners and Admins now get a larger allowance"
author: Justin
date: 2026-12-08
branch: rate-limit-and-404s
cost: { minutes: 28, tokens: 338560 }
id: l-d4fb1c86
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/pages.rs
  - app/templates/_load_guard.html
  - native/relay-server/src/harden/limits.rs
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/src/harden/mod.rs
  - app/static/security.js
  - native/relay-server/src/web/statics.rs
  - native/modules/crew/src/routes.rs
  - app/templates/admin.html
  - app/modules/crew/templates/crew.html
---

## Decided
Issues 832-835. Page files have their own large allowance and are cached by version. A signed-in Owner or Admin gets a further allowance once the ordinary one is used up. A browser navigation that is limited or finds nothing gets a self-contained page.
The HTTPS panel offers HTTP/2; with HTTP/1.1 a browser allows six connections and each tab holds several for live updates, so a second tab stalled. An HTTP/2 request is reshaped to look like HTTP/1.1 (Host header, path-only URL, one Cookie header) so routes need no change. Plain ports stay HTTP/1.1.

## Tried and ruled out
- Counting static files apart was not enough on its own: with all modules on, one panel load is about 74 other requests, so 25 loads in a minute still hit 1200.
- The big drain was a long-poll the Rust port never held: the NDI page re-asked as soon as it was answered.
- hyper-util's http1_only on the plain ports: it does not hold for a connection served with upgrades and still answered HTTP/2.

## Watch out
- When porting or adding a ?since= long-poll, check the route really waits; count a page's requests in a real browser with every module on.
- The panel is HTTP/1.1 only, so a browser allows six connections; with several held streams per tab, a second tab can stall. Not fixed here.
- A browser past a certificate warning loads the crew page but refuses its service worker.

In the code: native/relay-server/src/harden/, native/modules/ndi/src/routes.rs (snapshot), app/templates/_load_guard.html.
- HTTP/2 has no header read timeout, so a connection that asks nothing in that time is dropped by the listener.
- The desktop app's proxy and the hardware panels offer no ALPN, so they stay on HTTP/1.1; the desktop window keeps the six-connection limit.

In the code: native/relay-server/src/net/serve.rs (as_http1, accept_loop), net/tls.rs.
