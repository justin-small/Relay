---
title: "A module ported to Rust keeps a stub in the app, because the app's config cleaning drops the switch of any module it does not know"
author: Justin
date: 2026-11-29
branch: ndi-rust-658-remove-python
cost: { minutes: 20, tokens: 127991 }
id: l-7788cacd
scope: repo
status: active
src: agent
touches:
  - app/modules/__init__.py
  - app/modules/ndi/__init__.py
---

## Decided
Issue 658, 2026-11-29, Justin accepted the load numbers as enough: the Python NDI code and the RELAY_RUST_NDI switch were removed, but app/modules/ndi stays as a stub (manifest, permissions, page, scripts, styles, settings kept as saved, health says the Rust server is not serving it) and starts nothing. Its templates and static files stay because the Rust server draws the pages from them.

## Tried and ruled out
Deleting the whole Python module: `clean_config` rebuilds `cfg["modules"]` from only the modules the app knows, so the next config save by the app would drop `modules.ndi.enabled` and switch NDI off. Adding "ndi" to RETIRED_MODULES would also delete its settings, which the Rust module still owns.

## Watch out
Any module moved fully to Rust needs the same stub until the app stops writing config. The stub's `clean` must return the saved dict untouched, since the Rust side cleans the keys.

In the code: app/modules/ndi/__init__.py, app/modules/__init__.py (`clean_config`, `RETIRED_MODULES`).
