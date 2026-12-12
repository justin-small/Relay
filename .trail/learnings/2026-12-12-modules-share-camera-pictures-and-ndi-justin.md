---
title: "Modules share camera pictures and NDI PTZ through core capabilities, and no trigger can override the tally interlock"
author: Justin
date: 2026-12-12
branch: cameras-1-rtsp
cost: { minutes: 22, tokens: 457960 }
id: l-bca15e83
scope: repo
status: active
src: agent
touches:
  - README.md
  - app/modules/cameras/static/cameras.js
  - app/modules/cameras/static/player.js
  - app/modules/cameras/static/view.css
  - app/modules/cameras/static/view.js
  - app/modules/cameras/templates/cameras.html
  - app/modules/signage/static/player.js
  - app/static/layout-render.js
  - app/static/layout.css
  - native/modules/cameras/src/lib.rs
---

## Decided
Issue 455. A module cannot depend on another, so the multiview gets camera pictures and the camera module moves NDI cameras through
capabilities declared in core. Multiview boxes decode with ffmpeg only when it is installed, fed on stdin so it opens no connection.
Planning Center item triggers are an automation action, not a second trigger path. Slide tags, rules and board buttons never
override the on-Program block; only a person on the Cameras page can.
In the code: PICTURES and PTZ_NDI in relay-core caps, the camera module's decode and ptz files.

## Tried and ruled out
Decoding H.264 in Relay: it would add a decoder dependency for one optional feature.

## Watch out
Justin asked for these stages to be merged into the one pull request without running tests. RTMP, SRT, RTP, WebRTC, multiview,
ONVIF and VISCA moves and NDI PTZ compiled but never ran against a camera or a fake; the NDI pan direction is a guess.
