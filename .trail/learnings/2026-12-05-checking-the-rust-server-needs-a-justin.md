---
title: "Checking the Rust server needs a real browser: no-referrer made it refuse its own sign-in forms"
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 23, tokens: 267128 }
id: l-5ba2c1c3
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/modules/intercom_remote/src/routes.rs
  - native/relay-server/src/accounts/page.rs
  - native/relay-server/src/gate.rs
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/tests/hardening.rs
  - native/relay-server/tests/listeners.rs
  - tests/test_browser.py
  - tests/test_rust_hardening.py
---

## Decided
The server sends Referrer-Policy same-origin. With no-referrer a browser posts HTML forms with Origin: null and the cross-site check refuses them, so nobody could sign in from a browser, while every HTTP test passed.

## Tried and ruled out
Trusting route parity as proof the port was complete: all routes answered, yet three user-facing bugs (sign-in forms, saved appearance, the remote feed's lane picker) showed only once the browser test drove the Rust server.

## Watch out
HTTP clients in tests send no Origin, so they never exercise the cross-site check the way a page does.
In the code: native/relay-server/src/harden/layer.rs, tests/test_browser.py.
