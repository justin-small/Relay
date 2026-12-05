---
title: "Stress runs leave synthetic NDI cameras running if the script is cut off, and they skew later measurements"
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 23, tokens: 120931 }
id: l-cac768b3
scope: repo
status: active
src: agent
touches:
  - tools/stress_ndi_sender.py
  - tools/stress.py
  - native/relay-ndi/crates/relay-ndi/src/ffi.rs
  - native/relay-ndi/crates/relay-ndi/src/sink.rs
  - native/relay-bus/crates/relay-bus/src/output.rs
  - native/modules/ndi/src/bus.rs
---

## Decided
Before any stress run, check for leftover synthetic cameras and stop them; start the script with output sent to a file, not a pipe to head or grep that can close early.

## Tried and ruled out
Trusting the first loaded runs: seven old camera processes from earlier crashed runs were still sending, so those runs carried extra load and one name was already taken ("NDI would not create the output").

## Watch out
- A script cut off by a closed pipe never reaches its cleanup, so its cameras keep running.
- The loaded state needs six cameras to fill 32 lanes; with fewer, the old harness crashed (now patched to patch only the lanes the cameras fill).
- On a Mac, the NDI runtime must be found through NDI_RUNTIME_DIR_V6 pointing at a folder holding libndi.dylib (the Scan Converter app has one; the other NDI apps only have libndi_advanced.dylib).

In the code: tools/stress.py (Load.start), tools/stress_ndi_sender.py; check with `pgrep -fl stress_ndi_sender`.
