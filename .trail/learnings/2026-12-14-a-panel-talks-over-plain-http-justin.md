---
title: "A panel talks over plain HTTP with its own key, one short request per tenth of a second, not through the intercom"
author: Justin
date: 2026-12-14
branch: panel-p4
cost: { minutes: 127, tokens: 1497379 }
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
Not changed yet. After this round of panel features the 10 inch panel's signed image takes the whole app slot (the build reports 0 percent free). It has never been released, so its partitions can still change without recovering panels by cable; the older 7 inch panel's cannot.
Justin asked for bigger slots before the 10 inch panel's first release, after its image filled 1.875 MB. It now has its own table with two 6 MB slots; the frozen 7 inch panel keeps 1.875 MB. The emulator boots the 10 inch table. This replaces the earlier note here saying the slots were still full.

## Tried and ruled out
Reusing the panel's streaming HTTP reader for the answers: it only ends a chunked body, so every answer with a length looked like it never finished and the press died after one chunk.
Adding the intercom library for the chip: it cannot fit in the slot, it is a developer preview, and only the older toolchain was found to be supported. Intercom sign-ins also belong to people, not devices.

## Watch out
The emulator has no microphone and sends silence; real audio is only proven on a board.
In the code: native/modules/talkback/src/talk.rs, firmware/relay-display/main/talk_view.cpp, talk_reply in talk_format.h.
Anything that only exists on the new chip (audio codec, display driver) is not exercised by the emulator: build it for that board and say it was not tried on hardware.
In the code: firmware/relay-display/main/talk_mic.cpp stubs the codec off the P4; new menu entries are guarded by board or CONFIG_RELAY_PAGING.
Anything a panel's admin checkbox depends on must not be offered only once that checkbox is ticked: talk lanes are listed to panels only when one may talk, so the checkbox is shown from the module being on. Check the panel drawer in a real browser; the server tests passed while the checkbox was unreachable.
In the code: firmware/relay-display/partitions.csv is shared by both boards; R.panelHooks.talkOn in app/modules/talkback/static/talkback.js; the Windows build script takes no --release flag.
The slot size is stated in three places that must agree: the board's partition table, the board header (the panel refuses a larger update offer) and Relay's per-board list (it refuses a larger upload). The partition table filename is set per board, not in the shared defaults file, which is applied after the board file and would override it. A board flashed with the old table needs one serial flash.
In the code: firmware/relay-display/partitions.jc8012p4a1c.csv, RELAY_APP_SLOT_BYTES in main/boards/, BOARDS in native/relay-show/src/firmware.rs, NVS_OFFSET in tests/conftest.py.
