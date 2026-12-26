---
title: "Speaker detection ignored its thread limit because the engine's public setting refuses that model, and the stress rerun confirmed the other load fixes"
author: Justin
date: 2026-12-26
branch: fix/diarizer-threads-1216
cost: { minutes: 24, tokens: 71958 }
id: l-9a8b181a
scope: repo
status: active
replaces: l-07a785f6
src: agent
touches:
  - native/relay-diar/examples/fake_engine.rs
  - native/relay-diar/src/ffi.rs
  - native/relay-diar/Cargo.toml
  - native/relay-captions/src/offline/load.rs
  - native/relay-diar/src/lib.rs
  - native/relay-captions/src/offline/speakers.rs
  - native/relay-captions/src/offline/install.rs
---

## Decided
- Issue 1216: the speech library's public thread setting only accepts a transcription model. For a speaker model it does nothing and returns 0, and the engine runs eight spinning threads. Relay now calls the library's own internal setting by its compiled name. Captions plus two talkback lanes went from 9.7 cores to 5.2, with the same turns.
- One thread is enough: 240 s of speech took 27 s.
- Stress rerun of 2026-12-26: phone refusals, slow route pages, alert pages and network map delays are fixed.
- Issue 1217, lost NDI sound, was the test: attaching a debugger to trim memory stopped Relay about 5 s, past the 2 s limit.

## Tried and ruled out
- Limiting threads by environment variable: reading the source, that can only work where the library uses OpenMP, so not everywhere Relay runs.

## Watch out
- The compiled name is not a public promise. Check it when the pinned engine version changes; without it labels still work, on eight threads.
- On the stress rig both old and new builds often list only 4 of 7 cameras. Restart until all 7 are there, or speech gets no sound.
- WSL stops when the last SSH session ends, and the rig with it.

In the code: native/relay-diar/src/ffi.rs (SET_THREADS), native/relay-captions/src/offline/load.rs. On the PC: /root/prof-main (full2.sh, procs.py). Upstream: parakeet_capi_set_concurrency in parakeet_capi.cpp, kDefaultThreads in ggml_graph.cpp.
