---
title: "Network cameras are passed through to the browser, and their library connects through a loopback forwarder"
author: Justin
date: 2026-12-12
branch: cameras-1-rtsp
cost: { minutes: 2, tokens: 26239 }
id: l-260d3c53
scope: repo
status: active
replaces: l-d54411f8
src: agent
touches:
  - README.md
  - app/modules/cameras/static/cameras.css
  - app/modules/cameras/static/cameras.js
  - app/modules/cameras/templates/cameras.html
  - desktop/src-tauri/Cargo.lock
  - docs/modules.md
  - native/Cargo.lock
  - native/modules/cameras/Cargo.toml
  - native/modules/cameras/src/feed.rs
  - native/modules/cameras/src/forward.rs
---

## Decided
Issue 455 (cameras). Justin chose the whole issue as stacked PRs with sub-issues 956 to 961; H.264 passed through to the browser, never transcoded; multiview decodes through an optional, operator-installed ffmpeg; share links are secret, revocable and LAN-only; PTZ includes a tally interlock, board buttons and ProPresenter and Planning Center triggers.

The RTSP library opens its own TCP connection, so it dials a one-use loopback port and the bytes go on through the host's routed network. That keeps the operator's port choice without forking the library or writing an RTSP client.

## Tried and ruled out
Binding the library's socket to the routed address: a source address alone does not pin the port. Listing the camera password map as a secret setting: core only seals top-level text values, so each password is sealed with the core secrets capability.

Opening the test server's panel in the built-in browser: it refuses the self-signed certificate. The player was checked instead on a small local plain-HTTP page that loads the real page script and serves a clip recorded from the fake camera.

## Watch out
RTSP runs interleaved over TCP only. The path from a live server to a real browser, and real cameras, were not tried.

In the code: native/modules/cameras/src/forward.rs, feed.rs, service.rs; app/modules/cameras/static/cameras.js; tests/_fake_camera.py (set CAMERAS_DUMP in the Rust camera test to record the clip).
