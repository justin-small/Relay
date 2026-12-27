---
title: "An M32 loses replies when Relay loads it at full pace, and Relay's WING subscription may take the desk's only update slot"
author: Justin
date: 2026-12-27
branch: work/issues-1211-1214
cost: { minutes: 8, tokens: 176022 }
id: l-a5d76f1d
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/drivers.rs
  - tools/release_tools.py
  - tools/fetch_cloudflared.py
  - native/modules/blackmagic/src/atem.rs
  - tests/_live.py
  - native/modules/audio_mixers/src/ah.rs
  - native/modules/audio_mixers/src/wing_meters.rs
  - native/modules/propresenter/src/client.rs
---

## Decided
Read-only test against live gear on 2026-12-27 (development build, 45 seconds). Avantis, WING Compact, M32C, two ATEMs and ProPresenter 7.13.2 all connected and stayed connected. The WING's native meters worked on a real desk for the first time. No fix has been made yet; Justin has been asked.
The M32 left 97 of 1,352 values unanswered, so some channels, buses and a DCA stayed blank. Relay asks for everything again only until any one name arrives, so single lost replies are never retried.

## Tried and ruled out
Blaming the test's filter: asking the M32 directly at the same pace lost 25 of 640. A quarter of the pace lost none, and the missing values all answered when asked one at a time.

## Watch out
The Mac was on Wi-Fi, which may contribute; a wired run was not tried.
Forum users say a WING gives OSC updates to one client only, so Relay may cut off another controller. Not confirmed on the desk: the request was blocked, so live WING updates are untested.
Avantis faders, mutes and AH-Net were not tested, nor any control.
For live gear, put a filter that passes only read requests between a throwaway Relay and the devices.

In the code: native/modules/audio_mixers/src/drivers.rs (PACE 40 per 20 ms, ask_everything, the named flag in packet and udp_session, Wing::osc_keepalive sends /*S).
