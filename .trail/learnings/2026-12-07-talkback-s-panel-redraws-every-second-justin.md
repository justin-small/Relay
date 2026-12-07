---
title: "Talkback's panel redraws every second, so anything typed or picked must survive the redraw; the meter has its own faster poll"
author: Justin
date: 2026-12-07
branch: talkback-lane-picks-lost
cost: { minutes: 15, tokens: 131600 }
id: l-a8809350
scope: repo
status: active
src: agent
touches:
  - app/modules/talkback/static/talkback.js
  - tests/test_browser.py
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/talkback/tests/talkback.rs
---

## Decided
First live run (2026-12-07): ElevenLabs Scribe v3 Live connected and transcribed with speaker ids. Telling two voices apart is still untried.
A lane's draft object is kept across refreshes, a speaker name is saved by an explicit button, and meters poll a small levels route about ten times a second.

## Tried and ruled out
Driving the meter from the whole-page state: once a second, unusable.

## Watch out
Card handlers close over the lane's draft object. Replacing it on refresh made every pick vanish while Save still answered OK, which surfaced as "Pick the audio bus lane". Tests that act right after page load miss it; wait for a couple of refreshes first.
The browser test's Sign out check failed in these runs, in a part the change does not touch; not checked on main.

In the code: app/modules/talkback/static/talkback.js (take, fields, speakerRow), GET /api/admin/talkback/levels, tests/test_browser.py.
