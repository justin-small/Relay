---
title: "Server hardening is built once as layers in the Rust server, with limits counted per client address and a tunnel's clients told apart by X-Forwarded-For"
author: Justin
date: 2026-11-28
branch: server-hardening-691
cost: { minutes: 19, tokens: 418679 }
id: l-01796926
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/src/harden/mod.rs
  - native/relay-server/tests/hardening.rs
  - tests/test_rust_hardening.py
  - app/audiobus_remote.py
  - native/relay-server/src/net/serve.rs
  - native/relay-server/src/gate.rs
---

## Decided
Issue 691: the protections (body caps, timeouts, connection caps, Host and Origin checks, rate limits, security headers, a Content-Security-Policy and a refused-request log) are core layers in `relay-server`, applied to every listener, with no Python work. Inline scripts are allowed by hash (computed from the page as it is sent), not by `'unsafe-inline'`. An account locks after 20 failures from anywhere, an address after 5, and the lock-outs are kept in `lockouts.json` beside config.json so a restart does not forgive them. The Security page exists only where the Rust server draws `/admin` (it passes `hardening` to `admin.html`), so the Python-rendered template and the recorded renders are unchanged.

## Tried and ruled out
- Buffering the login form in the layer to rate-limit by account: the layer cannot read a body without holding it, and the username is known only in the sign-in handler, so per-account counting lives in `Lockout`.
- One cap per connection address for everything: a tunnel (`cloudflared`) opens a connection per remote client from 127.0.0.1, so loopback is exempt from the per-address connection cap, and a loopback peer's requests are counted under its first `X-Forwarded-For` address (the accounts' own rule).
- An allow-list of known IPs only: remote access serves the install at a public host name, so a module that is on adds names through `Module::hosts`.

## Watch out
- `hyper`'s `header_read_timeout` is also the idle time of a kept-alive connection; only a connection that never finished its first request is logged as a slow header.
- A route that reads a cut body returns its own error (a 400, or a 502 from the app behind), so the layer overrides it with 413 or 408 from a flag the guarded body sets.
- In `admin.html` a new block needs `{% endif -%}` and the script line inside the flag, or every recorded render differs by a newline.
- `bandit` fails on `app/audiobus_remote.py:61` (B310) on main already; it is not from this change.

In the code: `native/relay-server/src/harden/`, `net/serve.rs` (accept loop), `relay-auth/src/lockout.rs`, `tests/test_rust_hardening.py` (real server plus a browser CSP check).
