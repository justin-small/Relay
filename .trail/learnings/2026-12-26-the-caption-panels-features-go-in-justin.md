---
title: "The caption panels' features go in the signage apps, not the crew app, as a live display with none of the panels' limits"
author: Justin
date: 2026-12-26
branch: main
cost: { minutes: 30, tokens: 303345 }
id: l-ca4a9e38
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/modules/button_surface/src/lib.rs
  - native/modules/signage/src/panel.rs
  - native/modules/signage/src/lib.rs
  - native/modules/ndi/src/service.rs
  - native/modules/ndi/src/routes.rs
  - native/modules/audio_mixers/src/panel.rs
  - native/modules/audio_mixers/tests/desks.rs
  - native/modules/parent_paging/src/routes.rs
  - tests/test_auth_live.py
---

## Decided
Justin, 2026-12-25: phones, tablets and TVs get everything the caption panels do, in the signage app. A first version went into the crew app and he had it moved: "the functionality was added to the wrong app". He also did not want the panels' pane layout or their limits, so feeds are arranged by the app, any number of them.

A live display checks in like a panel, so Relay's Panels page names it, locks it and allows it buttons and talk with no new pages. It is a choice made on the device and needs no crew account.

## Tried and ruled out
Showing the bar with the feeds button on every touch: it covered the buttons at the bottom of a full-screen service just as they were pressed. Showing it only for touches outside anything pressable: a signage page takes every touch, so a display showing only that had no way back to its feeds. Now a signage page and a feed's name both bring it up.

## Watch out
The demo Relay refuses panel talk, so talking has not been heard end to end from either app.

In the code: apps/signage-apple and apps/signage-android (Live, LiveView, Feeds, Wire, PagingLink); whole=1 on the panel streams asks for what a panel's small screen has no room for.
