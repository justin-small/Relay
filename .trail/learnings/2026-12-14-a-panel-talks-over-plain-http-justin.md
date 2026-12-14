---
title: "A panel talks over plain HTTP with its own key, one short request per tenth of a second, not through the intercom"
author: Justin
date: 2026-12-14
branch: panel-p4
cost: { minutes: 100, tokens: 1198116 }
id: l-9e673395
scope: repo
status: active
src: agent
touches:
  - docs/guide/src/51-panels.md
  - docs/rust-server.md
  - firmware/relay-display/README.md
  - firmware/relay-display/main/CMakeLists.txt
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/caption_view.cpp
  - firmware/relay-display/main/caption_view_format.h
  - firmware/relay-display/main/captions.cpp
  - firmware/relay-display/main/feed_format.h
  - firmware/relay-display/main/feeds.cpp
---

## Decided
Push to talk on a panel (issue 827) is proven by a per-panel key that Relay gives out only while the operator lets that panel talk, the same trust as the panel's button presses. Audio goes as short POSTs with a press id and a rising sequence number, so a captured request cannot be replayed. The panel reads each answer by its length, because the connection stays open.
The older 7 inch panel is feature-frozen. The emulator runs the older chip with the 10 inch screen size and features, because no emulator exists for the new chip, so shared panel code must build with both toolchain versions.

## Tried and ruled out
Reusing the panel's streaming HTTP reader for the answers: it only ends a chunked body, so every answer with a length looked like it never finished and the press died after one chunk.

## Watch out
The emulator has no microphone and sends silence; real audio is only proven on a board.
In the code: native/modules/talkback/src/talk.rs, firmware/relay-display/main/talk_view.cpp, talk_reply in talk_format.h.
Anything that only exists on the new chip (audio codec, display driver) is not exercised by the emulator: build it for that board and say it was not tried on hardware.
In the code: firmware/relay-display/main/talk_mic.cpp stubs the codec off the P4; new menu entries are guarded by board or CONFIG_RELAY_PAGING.
