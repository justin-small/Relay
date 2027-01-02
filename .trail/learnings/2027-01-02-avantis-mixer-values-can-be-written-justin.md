---
title: "Avantis mixer values can be written over AH-Net under the same number they are read with, and offline Director is enough to try it"
author: Justin
date: 2027-01-02
branch: feat/avantis-1289
cost: { minutes: 35, tokens: 391262 }
id: l-8f862ef1
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/channel.rs
  - native/modules/audio_mixers/src/channel_read.rs
  - native/modules/audio_mixers/src/routes.rs
  - native/modules/audio_mixers/src/pairing.rs
  - native/modules/audio_mixers/src/panel_routes.rs
  - firmware/relay-display/main/mixer_format.h
  - firmware/relay-display/main/test_native.cpp
  - app/modules/audio_mixers/static/audio_mixers.js
  - native/modules/audio_mixers/src/ah.rs
  - native/modules/audio_mixers/src/service.rs
---

## Decided
For issue 1289 Relay now writes pan, send pre or post and input group assignment over AH-Net, since no published MIDI message sets them. Only single mixer values are written, each read back. Proven against Avantis Director V2.03 running offline; never on a real desk.
Quit Avantis Director before running the Python suite, then reopen it for manual checks. The mixer live test saves a desk at the local address and expects nothing to answer; an offline Director does, so one assertion gets a success instead of a refusal. The same run passed with Director quit.

## Tried and ruled out
Writing a whole processing record (set-status) for the other controls: it would overwrite changes made at the desk in the meantime. Director handles a message per parameter, so map those.
Reading it as a fault in the branch: it was not.

## Watch out
Director does not link the two sides of a stereo mix: write both. It accepts an out of range pan without clamping. The order of groups among the buses is still inferred, and unknown with stereo groups.
Gaps listed as "no published message" are mostly reachable: Director keeps its symbols, so disassembling each class's EntrypointMessage shows its opcodes.

In the code: native/modules/audio_mixers/src/channel.rs (write), channel_read.rs (buses_of). Mixer object "Input Mixer" on TCP 51321; frame F0, words 1, object, own, opcode = parameter, length, payload, F7.
The test traffic reaches Director's open show.

In the code: tests/test_audio_mixers_live.py, "saving a baseline needs a connected desk"; Director listens on 51325 and 51321.
