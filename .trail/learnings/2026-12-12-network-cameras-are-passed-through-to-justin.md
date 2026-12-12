---
title: "Network cameras are passed through to the browser, and their library connects through a loopback forwarder"
author: Justin
date: 2026-12-12
branch: cameras-1-rtsp
cost: { minutes: 28, tokens: 309284 }
id: l-d54411f8
scope: repo
status: active
src: agent
touches:
  - native/modules/cameras/src/onvif.rs
  - native/modules/cameras/src/feed.rs
  - native/modules/cameras/src/service.rs
  - native/relay-server/src/modules.rs
  - native/relay-server/Cargo.toml
  - native/modules/cameras/src/routes.rs
  - native/modules/cameras/src/lib.rs
  - native/modules/cameras/tests/camera.rs
  - native/modules/cameras/tests/parsing.rs
  - app/modules/cameras/templates/cameras.html
---

## Decided
Issue 455 (cameras). Justin chose the whole issue as stacked PRs with sub-issues 956 to 961; H.264 passed through to the browser, never transcoded; multiview decodes through an optional, operator-installed ffmpeg; share links are secret, revocable and LAN-only; PTZ includes a tally interlock, board buttons and ProPresenter and Planning Center triggers.

The RTSP library opens its own TCP connection, so it dials a one-use loopback port and the bytes go on through the host's routed network. That keeps the operator's port choice without forking the library or writing an RTSP client.

## Tried and ruled out
Binding the library's socket to the routed address: a source address alone does not pin the port. Listing the camera password map as a secret setting: core only seals top-level text values, so each password is sealed with the core secrets capability.

## Watch out
RTSP runs interleaved over TCP only. Playback in a real browser and real cameras were not tried: the built-in browser refuses the test server's self-signed certificate.

In the code: native/modules/cameras/src/forward.rs, feed.rs, service.rs; tests/_fake_camera.py.
