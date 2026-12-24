---
title: "A panel sounds a tone only for what it is showing: alerts that flash, and new pages on a Parent paging pane"
author: Justin
date: 2026-12-23
branch: feat/panel-release-and-paging
cost: { minutes: 20, tokens: 257148 }
id: l-57fe920d
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/chime_format.h
  - firmware/relay-display/main/chime.h
  - firmware/relay-display/main/chime.cpp
  - firmware/relay-display/main/talk_mic.h
  - firmware/relay-display/main/talk_mic.cpp
  - firmware/relay-display/main/intercom_client.cpp
  - firmware/relay-display/main/paging_format.h
  - firmware/relay-display/main/paging_client.cpp
  - firmware/relay-display/main/alert_view.cpp
  - firmware/relay-display/main/CMakeLists.txt
---

## Decided
The 10-inch panel plays tones for flashing alerts and for pages that newly appear in the list of a Parent paging pane. No sound for stage messages. A tone waits for push-to-talk to close, and one already sounding is cut.
## Tried and ruled out
Sounding pages on panels that show another feed: children's names and pages go only to a paired room panel, which asks Relay only while that pane is shown.
## Watch out
Headset playback state belongs to whoever holds the play lock; play through the shared play call, not the headset directly. Not heard on real hardware: no 10-inch panel was plugged into the build PC.
In the code: firmware/relay-display/main/chime.cpp, talk_play in talk_mic.cpp, paging_heard in paging_format.h.
