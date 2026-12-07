---
title: Talkback members read their lanes signed in with their Relay account; guests use a PIN per lane
author: Justin
date: 2026-12-07
branch: talkback-lane-members-843
cost: { minutes: 48, tokens: 532590 }
id: l-414dd4dd
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/access.rs
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/roster.rs
  - native/modules/talkback/src/feed.rs
  - native/modules/talkback/src/member.rs
  - native/modules/talkback/src/viewer.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/routes.rs
  - app/modules/talkback/templates/crew.html
---

## Decided
Justin chose, for issue 843: membership is a list of account ids per lane in the module's settings. Members read on a Talkback tab of the HTTPS crew page, so turning an account off ends access. The public /talkback page stays for guests with a PIN per lane; the old single PIN is copied to every existing lane. Crew chat and panel push-to-talk were not built yet, so their parts stay with those issues.

## Tried and ruled out
A personal PIN per crew member, and lane PINs only: both leave nothing that ends one person's access when their account is turned off.

## Watch out
The server redacts only secret settings that are strings, so the lane PIN hashes are stored as one JSON-encoded string, not an object.
Enabling the crew module on the browser test's shared server runs it into the panel's request limit (429), so the crew-tab check starts a server of its own.
In the admin snapshot `lanes` is the audio bus; the talkback lanes are `talk_lanes`.

In the code: native/modules/talkback/src/access.rs, settings.rs (lane_pins, members), member.rs; tests/test_browser.py.
