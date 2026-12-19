---
title: "A demo Relay cannot show panel push-to-talk words, because rehearsal mode refuses the talk"
author: Justin
date: 2026-12-19
branch: panel-talk-827
cost: { minutes: 64, tokens: 603526 }
id: l-a1c1e89d
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/talk_view.cpp
  - firmware/relay-display/main/talk_view.h
  - firmware/relay-display/main/caption_view.cpp
  - firmware/relay-display/main/talk_format.h
  - firmware/relay-display/main/test_native.cpp
  - firmware/relay-display/main/talk_mic.cpp
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - native/modules/talkback/src/talk.rs
  - firmware/relay-display/tests/fake_relay.py
  - firmware/relay-display/tests/test_talk_view.py
---

## Decided
To see spoken words from a panel appear in talkback, run Relay outside rehearsal mode with a real transcription backend (a key, or an installed offline model). The talk route refuses in rehearsal mode and the panel reads "Relay cannot transcribe" after the first chunk.
Public board-support listings for the 10.1" panel agree with the firmware's microphone pins (codec output on GPIO11). The gain and real speech are still untried on a board.
The panel records push-to-talk audio continuously and sends it separately, and drops the first 100 ms after opening the microphone. Gain stays 30 dB.

## Tried and ruled out
Using the faked-hardware demo Relay for the hardware talk test: it can show the refusal and the request arriving, never the words.
Reading one chunk, sending it and waiting for the reply: over a slow link (about a quarter second a request) speech was lost and "testing one two" was transcribed as unrelated words.
Lowering the gain because the whole hold's peak read full scale: the peak was only the codec's start click; speech peaked near a tenth of full scale.

## Watch out
In the code: `open` in native/modules/talkback/src/talk.rs (`demo()`); pins in main/boards/jc8012p4a1c.h.
A single peak number per hold cannot tell clipping from one click; log it per chunk before changing gain. On a slow link sending can finish well after recording, so the screen must change state when recording stops.

In the code: firmware/relay-display/main/talk_view.cpp (capture task), talk_mic.cpp (talk_mic_open).
