---
title: The desktop app window likely cannot open WebSockets because its certificate-pinning proxy drops the upgrade
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 1, tokens: 1038 }
id: l-c91d0348
scope: repo
status: active
src: agent
touches:
  - desktop/src-tauri/src/proxy.rs
  - app/modules/intercom/static/crew.js
---

## Decided
Nothing changed yet, because this was only found by reading code and was not reproduced; a separate task was proposed to confirm and fix it.

## Tried and ruled out
Not tried.

## Watch out
The panel can look fine while WebSocket features (intercom) fail only in the app window, because EventSource live updates stream through the proxy but the upgrade headers are dropped.

In the code: desktop/src-tauri/src/proxy.rs, HOP_BY_HOP includes "connection" and "upgrade", and the http1 server has no upgrade handling. app/modules/intercom/static/crew.js opens /intercom/ws on location.host.
