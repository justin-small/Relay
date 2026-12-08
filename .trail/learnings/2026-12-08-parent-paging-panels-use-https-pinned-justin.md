---
title: "Parent paging panels use HTTPS pinned by a code the operator compares, and panel button pages stay generic so core names no module"
author: Justin
date: 2026-12-08
branch: panels-lighting-paging-tally
cost: { minutes: 45, tokens: 993204 }
id: l-72b9bc48
scope: repo
status: active
src: agent
touches:
  - ".gitleaksignore"
  - native/relay-core/src/caps.rs
  - native/relay-show/src/panels.rs
  - native/relay-server/src/tally.rs
  - native/relay-server/src/app.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/web/buttons.rs
  - native/modules/lighting/src/lib.rs
  - native/modules/parent_paging/src/panels.rs
  - native/modules/parent_paging/src/settings.rs
---

## Decided
- #313: children's names go to a panel over HTTPS only (Justin chose this). The panel trusts no CA: both ends show a code made from its key and the certificate each saw, and after pairing the panel pins that certificate. The room assignment lives in the parent paging module's settings, not in core's panel registry.
- #380: lighting cue pages are the ordinary buttons feed with a page id, offered through a capability, not a lighting stream, because core never names a module.
## Tried and ruled out
- Plain HTTP with a per-panel key (as buttons use): not acceptable for names.
## Watch out
- Relay's certificate is replaced yearly and on new names, so paging panels must be paired again.
- Nothing of #246, #313 or #380 had been tried on a 10.1" P4 board on 2026-12-08: only the CrowPanel was plugged into desktop-3f.
- cargo mutants cannot build relay-server: it copies native/ only and relay-auth includes files from app/.
In the code: native/modules/parent_paging/src/panels.rs, firmware/relay-display/main/paging_client.cpp, relay-core caps PanelPages.
