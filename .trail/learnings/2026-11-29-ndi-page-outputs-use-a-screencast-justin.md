---
title: "NDI page outputs use a screencast for transparent pages too, and the NDI runtime from NDI Tools can run the loopback test"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 32, tokens: 390213 }
id: l-d8a38303
scope: repo
status: active
src: agent
touches:
  - tools/stress.py
  - native/modules/ndi/src/render.rs
  - native/modules/ndi/tests/loopback.rs
  - native/modules/ndi/src/service.rs
---

## Decided
Issue 658 follow-up: transparent page outputs use Chromium's PNG screencast, which keeps alpha, instead of screenshots: 47 fps at 720p against 15 to 20. Chromium's CPU is the summed CPU time of its process tree from `ps`, as a percent of one core over each 2 s window (0 on Windows). Other modules reach NDI through a `ndi` capability in core, and the Python module and the RELAY_RUST_NDI switch stay until `tools/stress.py http --loaded` is measured with real cameras.

## Tried and ruled out
Running the loopback test with NDI_RUNTIME_DIR_V6 set to an NDI Tools app's Contents/Frameworks: the runtime loads, but the finder never saw the test's own sender from inside the agent sandbox (probably local-network access). Not retried with the sandbox off.

## Watch out
`ps -o time=` is cumulative CPU time, so take deltas; `%cpu` is a lifetime average on Linux. Parse it with digits and dots only: f64 parsing accepts "nan" and "inf".

In the code: native/modules/ndi/src/render.rs (`setup`, `tree_cpu_seconds`), native/modules/ndi/tests/loopback.rs, native/relay-core/src/ndi.rs.
