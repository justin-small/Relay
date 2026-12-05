---
title: "Audio dropouts with many NDI cameras came from lane buffers smaller than the sound chunks, not a starved sender thread"
author: Justin
date: 2026-12-05
branch: ndi-perf-780-782
cost: { minutes: 27, tokens: 308534 }
id: l-693396ec
scope: repo
status: active
src: agent
touches:
  - native/modules/ndi/src/bus.rs
  - native/relay-ndi/crates/relay-ndi/src/sink.rs
  - native/relay-bus/crates/relay-bus/tests/live.rs
  - native/relay-bus/crates/relay-bus/src/input.rs
  - native/relay-bus/crates/relay-bus/src/engine.rs
  - native/relay-bus/crates/relay-bus/src/output.rs
  - app/static/audiobus.js
  - tools/stress.py
  - native/relay-ndi/crates/relay-ndi/benches/picture.rs
  - native/relay-ndi/crates/relay-ndi/Cargo.toml
---

## Decided
Each audio bus lane holds at least 1.5 times its input's largest chunk, capped at 100 ms. The size is read on the input side, so a stalled reader cannot inflate it.

## Tried and ruled out
The issue's suspect, a late feeder thread: measured wake gaps stayed under 8 ms and the NDI sinks underran only at startup. The cameras send 33 ms of sound at once, up to 10 ms late, into a 30 ms lane buffer.

## Watch out
The reported output underrun count adds the engine's per-lane underruns to the sink's own; log them separately before blaming the sink.
The release build can fail in webrtc-sys with "Permission denied" through the mbx cache; building with RUSTC_WRAPPER empty, the rustup cargo and a separate target folder worked.

In the code: native/relay-bus/crates/relay-bus/src/output.rs (lane_levels), native/relay-audio/src/bus.rs (status), tools/stress.py --max-underruns.
