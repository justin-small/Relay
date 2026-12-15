---
title: "A new panel view also needs its feed name added to Relay's panel registry, or Relay drops it"
author: Justin
date: 2026-12-14
branch: main
cost: { minutes: 6, tokens: 314397 }
id: l-180d606f
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/sound_format.h
  - firmware/relay-display/main/sound_view.h
  - firmware/relay-display/main/sound_view.cpp
  - firmware/relay-display/main/settings_format.h
  - firmware/relay-display/main/caption_format.h
  - firmware/relay-display/main/feed_format.h
  - firmware/relay-display/main/feeds.cpp
  - firmware/relay-display/main/panel_link_format.h
  - firmware/relay-display/main/caption_view_format.h
  - firmware/relay-display/main/captions.cpp
---

## Decided
- The Sound view (#149) was asked for as firmware only, since the meter data and web views existed. It also needed a small server change: the panel registry only keeps feed names it knows.
## Watch out
- Without it a panel's check-in loses that pane, and the admin page can neither show nor set the view. Nothing errors.
In the code: clean_feeds and reported_feeds in native/relay-show/src/panels.rs, feedText, feedOptions, feedValue and feedFromValue in app/static/admin.js; the firmware side is panel_link_format.h.
