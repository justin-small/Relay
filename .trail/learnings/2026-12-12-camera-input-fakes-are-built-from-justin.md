---
title: "Camera input fakes are built from the same libraries Relay uses, so they prove the wiring and not interop"
author: Justin
date: 2026-12-12
branch: cameras-956-fakes
cost: { minutes: 22, tokens: 409112 }
id: l-50beaab1
scope: repo
status: active
src: agent
touches:
  - README.md
  - app/modules/cameras/static/cameras.css
  - app/modules/cameras/static/cameras.js
  - app/modules/cameras/static/player.js
  - app/modules/cameras/static/view.css
  - app/modules/cameras/static/view.js
  - app/modules/cameras/templates/cameras.html
  - app/modules/ndi/static/ndi.js
  - app/modules/signage/static/player.js
  - app/static/layout-render.js
---

## Decided
Issue 956. Fake cameras are written in Rust in the module's tests, not MediaMTX plus ffmpeg: no download and nothing extra in CI. The RTSP, ONVIF and VISCA ones are shared with relay-mock by path; the RTMP, SRT and WebRTC ones are test-only so the mock does not pull those libraries.
## Tried and ruled out
Homebrew ffmpeg as the SRT source: it is built without libsrt.
## Watch out
The RTMP, SRT and WebRTC fakes share libraries with the client, so a real camera or server can still disagree. An SRT listener built on an already bound socket also needs the local port set, or the call is refused. Nothing was tried on a real camera and the NDI pan direction is unverified.
In the code: native/modules/cameras/tests/ (fake/, ingest/, camera.rs, moves.rs).
