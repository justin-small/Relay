---
title: Reusing camera picture buffers cuts allocation churn but not peak memory
author: Justin
date: 2026-12-05
branch: ndi-frame-pool-783
cost: { minutes: 51, tokens: 181242 }
id: l-89442089
scope: repo
status: active
src: agent
touches:
  - native/relay-ndi/crates/relay-ndi/src/recv.rs
  - native/modules/ndi/src/analysis.rs
  - native/modules/ndi/tests/analysis.rs
  - native/modules/ndi/tests/pool.rs
  - tools/stress.py
  - native/modules/ndi/src/pool.rs
  - native/modules/ndi/tests/loopback.rs
  - native/relay-ndi/crates/relay-ndi/src/find.rs
---

## Decided
Each NDI receiver keeps a few spare picture buffers (issue 783). The gain is allocation churn, not peak memory: peak is set by pictures queued or in use at once.

## Tried and ruled out
Judging the change with a purpose-built receive-only harness: its numbers could not be compared with the issue's. Measure with the issue's own setup (heap profiler build, stress tool, 6 cameras at 1080p, 50 HTTP workers), on main and the branch alike.
Reading a rise in sound underruns from profiled runs as a regression: without the profiler, three runs each had none on either side.

## Watch out
Lowering peak memory would need a shorter video queue, which was not tried. A reader that stalls longer than the spares cover still allocates.
Timing figures from heap-profiled runs are not trustworthy.

In the code: SPARE_BUFFERS and VIDEO_QUEUE in native/relay-ndi/crates/relay-ndi/src/recv.rs; tools/stress.py with cameras "1080:6"; relay-server built with a temporary dhat global allocator.
