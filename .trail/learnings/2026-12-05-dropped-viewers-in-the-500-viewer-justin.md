---
title: Dropped viewers in the 500-viewer stress run are macOS resetting connections once 128 are waiting to be accepted
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 57, tokens: 219133 }
id: l-85952bcd
scope: repo
status: active
src: agent
touches:
  - docs/modules.md
  - docs/rust-server.md
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/service.rs
  - native/modules/audio_mixers/tests/common/rig.rs
  - native/modules/audio_mixers/tests/desks.rs
  - native/modules/blackmagic/src/book.rs
  - native/modules/blackmagic/src/lib.rs
  - native/modules/blackmagic/src/routes.rs
  - native/modules/blackmagic/src/service.rs
---

## Decided
The server accepts connections on a thread of its own and serves them on the main runtime. macOS keeps at most `kern.ipc.somaxconn` (128) connections waiting, whatever `listen` asks for, and resets the rest; an accept loop sharing the runtime with the connection tasks fell behind. Over 20 alternating runs of 500 viewers on one Mac the median lost fell from 160 to 38. It is not zero: that part is the OS limit.

In the code: `Acceptor` in native/relay-server/src/net/serve.rs; test `connections_are_accepted_while_the_serving_runtime_is_busy` (old code fails at connection 128 with ECONNRESET).

## Tried and ruled out
- `tokio::task::unconstrained` on the accept loop: no reliable gain, so tokio's task budget was not the cause.
- A plain std thread blocking in `accept`: loses fewer still, but cancelling it when a listener moves is awkward.

## Watch out
- Single runs vary from 0 to 200 lost for the same binary, and machine load matters: alternate old and new over many runs.
- Building an exported copy of the repo against the shared target or mbx cache breaks later builds (stale crates, `webrtc-sys` "Failed to create scratch_path"). `cargo clean -p scratch` and one build with the rustup cargo fixed it.
