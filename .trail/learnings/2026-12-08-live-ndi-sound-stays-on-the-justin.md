---
title: "Live NDI sound stays on the receiver it started on, never moved to another"
author: Justin
date: 2026-12-08
branch: ndi-fewer-receivers-919
cost: { minutes: 7, tokens: 50605 }
id: l-8d456c4f
scope: repo
status: active
replaces: l-2efe2c30
src: agent
touches:
  - native/relay-ndi/crates/relay-ndi/src/recv.rs
  - native/modules/ndi/src/pool.rs
  - native/modules/ndi/tests/pool.rs
  - native/modules/ndi/tests/loopback.rs
  - tools/stress.py
---

## Decided
- A sound-only listener joins a receiver the source already has, else opens an audio-only one, and stays there until it leaves (issue 919).
- Receivers connect to a known address with no finder of their own: with the real NDI runtime on a Mac, such a receiver followed its source after a restart.

## Tried and ruled out
- Moving sound between receivers once the new one delivered a chunk. 12-camera full-load stress runs underran in 3 of 4; main in 0 of 2. The stress tool's analysis hold expires mid-run, which forces such a move. This cause is inferred, not proven.
- Pictures delaying sound on a shared receiver: a probe in one failing run saw no chunk wait 15 ms or more in a receiver queue.

## Watch out
- The version without moves has not had a stress run.
- A full-size receiver stays open while someone still hears it, even after the last picture viewer leaves.

In the code: `Pool::acquire_audio`, `receiver_with_sound`, `ANALYSIS_HOLD_S`, `tools/stress.py http --loaded --ndi 1080:12 --max-underruns 0`.
