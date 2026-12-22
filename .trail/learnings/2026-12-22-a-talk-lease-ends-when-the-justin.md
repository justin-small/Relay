---
title: "A talk lease ends when the microphone cannot be opened, but stays while a phone is out of its room"
author: Justin
date: 2026-12-22
branch: fix/1050-intercom-talking
cost: { minutes: 11, tokens: 235797 }
id: l-a993d65a
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom/src/arbiter.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/rooms.rs
  - app/modules/intercom/static/crew.js
  - tests/js/intercom_page.mjs
  - tests/js/intercom_tab.test.mjs
  - native/modules/intercom/tests/arbiter.rs
  - native/modules/intercom/tests/rooms.rs
  - native/modules/intercom/tests/live.rs
---

## Decided
Issue 1050. If the media server will not unmute a talker (down, or the phone is not in the room), the lease ends and the phone is told "no audio", so nobody is shown talking who cannot be heard. A phone leaving its room does not end the lease: it may be back after a Wi-Fi roam, and its track is opened again then.
The phone message is an ordinary "released" with a new reason, so wall panels and the remote page need no change.
In the code: native/modules/intercom (arbiter run, rooms enforce and participant_left).

## Watch out
The rejoin and refused-publish cases were only tested against stand-ins, not real phones.
