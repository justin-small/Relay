---
title: NDI page outputs use a screencast for transparent pages too; the loopback tests pass on real NDI once the source name is matched by its end
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 2, tokens: 26500 }
id: l-aa597326
scope: repo
status: active
replaces: l-d8a38303
src: agent
touches:
  - tools/stress.py
  - native/relay-ndi/crates/relay-ndi/src/send.rs
  - native/modules/ndi/tests/loopback.rs
  - native/modules/ndi/src/render.rs
---

## Decided
Issue 658 follow-up: transparent page outputs use Chromium's PNG screencast, which keeps alpha: 47 fps at 720p against 15 to 20 with screenshots. Chromium's CPU is the summed CPU time of its process tree from `ps`, as a percent of one core over each 2 s window (0 on Windows). Other modules reach NDI through a `ndi` capability in core. The Python module and the RELAY_RUST_NDI switch stay until `tools/stress.py http --loaded` is measured with real cameras.

## Tried and ruled out
Blaming the sandbox or macOS Local Network permission for the loopback test failing: it failed the same in the user's own Terminal. The finder did see the sender; NDI names a source "<machine> (<name>)" and the test looked for the bare name.

## Watch out
Run real-NDI tests with NDI_RUNTIME_DIR_V6 set to an NDI Tools app's Contents/Frameworks. Closing an NDI sender while another thread is inside a send aborts the process ("Rust cannot catch foreign exceptions"); `Sender::close` now waits for sends. `ps -o time=` is cumulative CPU time, so take deltas, and parse it with digits and dots only: f64 parsing accepts "nan" and "inf".

In the code: native/relay-ndi/crates/relay-ndi/src/send.rs, native/modules/ndi/tests/loopback.rs, native/modules/ndi/src/render.rs, native/relay-core/src/ndi.rs.
