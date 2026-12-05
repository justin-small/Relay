---
title: "The desktop app window carries WebSockets by upgrading both legs, with Host and Origin passed through unchanged"
author: Justin
date: 2026-12-05
branch: main
cost: { minutes: 3, tokens: 114466 }
id: l-f297ac01
scope: repo
status: active
replaces: l-c91d0348
src: agent
touches:
  - desktop/src-tauri/Cargo.toml
  - desktop/src-tauri/src/proxy.rs
  - desktop/src-tauri/src/main.rs
  - native/relay-server/src/harden/hosts.rs
  - desktop/src-tauri/src/backend.rs
  - native/relay-server/src/harden/layer.rs
  - native/relay-server/tests/hardening.rs
  - app/modules/intercom/static/crew.js
---

## Decided
The pinning proxy upgrades the webview leg and the TLS leg separately and then copies bytes. Host and Origin go through unchanged: the server compares Origin's authority with Host and allows loopback on any port, so rewriting either is unnecessary.

## Tried and ruled out
Rewriting Origin to the panel's port: it would no longer match the forwarded Host and the upgrade would be refused.

## Watch out
A change that rewrites Host in the proxy must rewrite Origin to match, or every write and WebSocket from the app window gets 403.
In the code: desktop/src-tauri/src/proxy.rs (forward, tests); native/relay-server/src/harden/hosts.rs (origin_ok).
