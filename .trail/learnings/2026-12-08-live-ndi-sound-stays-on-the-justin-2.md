---
title: "Live NDI sound stays on the receiver it started on, and one 12-camera run then passed"
author: Justin
date: 2026-12-08
branch: ndi-fewer-receivers-919
cost: { minutes: 2, tokens: 3159 }
id: l-af561f28
scope: repo
status: active
replaces: l-8d456c4f
src: agent
touches:
  - tools/stress.py
---

## Decided
- A sound-only listener joins a receiver the source already has, else opens an audio-only one, and stays there until it leaves (issue 919).
- Receivers connect to a known address with no finder of their own: with the real NDI runtime on a Mac, such a receiver followed its source after a restart.

## Tried and ruled out
- Moving sound between receivers once the new one delivered a chunk. 12-camera full-load stress runs underran in 3 of 4; main in 0 of 2. The stress tool's analysis hold expires mid-run, which forces such a move. This cause is inferred, not proven.
- Pictures delaying sound on a shared receiver: a probe in one failing run saw no chunk wait 15 ms or more in a receiver queue.

## Watch out
- Without the moves, one 12-camera full-load run had no underruns. One run is thin: the old version also passed one in four.
- A full-size receiver stays open while someone still hears it, even after the last picture viewer leaves.

In the code: `Pool::acquire_audio`, `receiver_with_sound`, `ANALYSIS_HOLD_S`, `tools/stress.py http --loaded --ndi 1080:12 --max-underruns 0`.
