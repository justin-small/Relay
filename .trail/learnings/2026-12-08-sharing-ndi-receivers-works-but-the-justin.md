---
title: "Sharing NDI receivers works, but the 12-camera full-load run may underrun more than before"
author: Justin
date: 2026-12-08
branch: ndi-fewer-receivers-919
cost: { minutes: 34, tokens: 300252 }
id: l-2efe2c30
scope: repo
status: active
src: agent
touches:
  - native/modules/ndi/src/pool.rs
  - native/relay-ndi/crates/relay-ndi/src/recv.rs
  - native/relay-ndi/crates/relay-ndi/src/sink.rs
  - native/relay-ndi/crates/relay-ndi/src/find.rs
  - native/relay-ndi/crates/relay-ndi/src/ffi.rs
  - native/modules/ndi/src/analysis.rs
  - native/modules/ndi/src/viewer.rs
  - native/modules/ndi/src/multiview.rs
  - native/modules/ndi/src/listen.rs
  - native/modules/ndi/src/service.rs
---

## Decided
- Sound-only listeners share a picture receiver, else open an audio-only one, and move only after the new receiver has delivered sound (issue 919).
- Receivers connect to a known address with no finder of their own: on this Mac with the real NDI runtime, such a receiver still followed its source after a restart.

## Watch out
- Not settled: at 12 1080p cameras with the full HTTP load, the branch had sound underruns in 2 of 3 runs and main in 0 of 2. At the lighter 10,50 steps both had none in 5 runs. 8 and 10 cameras had none. The user stopped further runs. Cause not investigated.
- No clear drop in CPU or thread count was measured.

In the code: `Pool::acquire_audio`, `Receiver::open_source`, `tools/stress.py http --loaded --ndi 1080:12 --max-underruns 0`.
