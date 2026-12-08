---
title: "Panel buttons: Relay makes the call with a per-panel key, and a tap while one is in flight is dropped"
author: Justin
date: 2026-12-08
branch: panel-buttons-223
cost: { minutes: 61, tokens: 636345 }
id: l-040607d5
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/panels.rs
  - native/relay-server/src/web/mod.rs
  - native/relay-server/src/lib.rs
  - native/relay-server/src/modules.rs
  - native/relay-server/Cargo.toml
  - native/relay-server/src/show.rs
  - native/modules/button_surface/Cargo.toml
  - native/modules/button_surface/src/settings.rs
  - native/modules/button_surface/src/http.rs
  - native/modules/button_surface/src/press.rs
---

## Decided
Issue 223. The outbound calls (Bitfocus Companion, webhook) live in the Panel buttons module; core only carries a generic button list to panels and a per-panel key. A panel is never told an address. The key is separate from the Planning Center control key, so letting a panel press gives no say over services.
A tap while a press is waiting is dropped, unlike the LIVE buttons which queue it: a webhook may not be safe to run twice.
In the code: native/modules/button_surface, native/relay-server/src/web/buttons.rs, firmware/relay-display/main/surface_*.

## Tried and ruled out
Reusing the Planning Center control key: it ties buttons to a module that may be off.

## Watch out
Test keys that look random (0123456789abcdef...) are flagged by gitleaks; use repeated letters. The admin page's panel_buttons end-to-end test lives in relay-server, so mutation testing the module needs that package's test too.
