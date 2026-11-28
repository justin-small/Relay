---
title: "Issue 724 puts the settings, AI models and blocklist-save routes in Rust, with the app asked only for the modules' view of the config and to wake its scheduler"
author: Justin
date: 2026-11-28
branch: rust-captions-stress-725
cost: { minutes: 8, tokens: 225494 }
id: l-dd37eb44
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/src/aimodels.rs
  - app/front.py
---

## Decided
Issue 724: POST /api/admin/config, GET /api/admin/ai and /api/admin/ai/models are the Rust server's (native/relay-server/src/settings_routes.rs), with CONFIG_PERMISSIONS checked before anything is saved and each saved field applied by calling Captions::restart / apply_parts / apply_ai and the hub directly. `follow` (the one-second config.json poll) is gone. The answer's `config` is the app's own config.redacted() (new /api/internal/config/redacted) because each module's public() view of its settings lives in the modules; this server's redacted() is the fallback. A zone change wakes the app's scheduler through /api/internal/scheduler/poke.
## Tried and ruled out
Applying module public() views in Rust: Module has no such method and the views are bespoke per module (OBS, Planning Center). Dropping the blocklist file watcher with `follow`: the app's own _watch_blocklist reloads a hand-edited file, so a small watch_blocklist stays (mtime of that one file only).
## Watch out
The Vercel catalogue test seam is the `Get` trait (like `Chat`), faked in tests/captions.rs; the real fetch is tested against a local HTTP server in relay-captions/tests/network.rs.
In the code: native/relay-server/src/settings_routes.rs, native/relay-captions/src/aimodels.rs (routes, Catalogue), native/relay-config/src/backup.rs, app/front.py.
