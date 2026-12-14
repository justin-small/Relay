---
title: "Offline speaker labels run in a second copy of Relay loading the engine library, at the model's default 21 second chunk"
author: Justin
date: 2026-12-14
branch: fix-mcp-cleaning
cost: { minutes: 92, tokens: 814861 }
id: l-a2e09472
scope: repo
status: active
src: agent
touches:
  - native/modules/mcp/src/settings.rs
  - native/modules/mcp/tests/properties.rs
  - app/static/aimodels.js
  - desktop/src-tauri/Cargo.lock
  - docs/guide/src/33-admin-panel.md
  - docs/stt-offline-models-spike.md
  - native/Cargo.lock
  - native/relay-captions/Cargo.toml
  - native/relay-captions/src/engine.rs
  - native/relay-captions/src/lib.rs
---

## Decided
Justin chose NVIDIA Nemotron 3 Diarization 8-bit at default settings (2026-12-14). The engine's server program cannot label speakers, so Relay starts itself again in a helper mode that loads the engine's library. At each pause the helper pads silence to fill the model's chunk and removes that silence from the times.
Format only new files, with max_width=200 and use_small_heuristics=Max, which matches the existing style.

## Tried and ruled out
- Shorter 10 s chunks for faster labels: looked better on a small tuning set, then scored worse on the full four sets.
- The engine's command-line tool: it reads all its input before answering, so it cannot run live.
`cargo fmt -p` on three crates rewrote over 150 files, including module test fakes pulled in by path, and the reformatted code then failed clippy.

## Watch out
Anything that embeds the server must ask the helper-mode function first thing in main, or the helper starts a second Relay.
In the code: native/relay-diar, native/relay-captions/src/offline/speakers.rs, docs/diarization-offline-spike.md.
There is no rustfmt config in the repo, so the default settings apply to anyone who runs it.
