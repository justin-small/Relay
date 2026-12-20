---
title: "Headsets on the 10-inch panel need our own radio firmware, and the headset code is its own panel component"
author: Justin
date: 2026-12-20
branch: panel-bluetooth-headset
cost: { minutes: 99, tokens: 1308763 }
id: l-371b5ad6
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/components/relay_headset/btc_l2cap_avdtp.cpp
  - firmware/relay-display/components/relay_headset/btc_host.cpp
  - firmware/relay-display/components/relay_headset/bt_classic.h
  - firmware/relay-display/main/audio_levels.h
  - firmware/relay-display/main/audio_levels.cpp
  - firmware/relay-display/main/device_pages.h
  - firmware/relay-display/main/device_pages.cpp
  - firmware/relay-display/main/caption_view.cpp
  - firmware/relay-display/main/talk_mic.cpp
  - firmware/relay-display/main/provision.cpp
---

## Decided
Justin, 2026-12-19: build AirPods support into panel firmware with Bluetooth and Audio settings sections. The radio half is Espressif's hosted slave plus a software Classic link layer, kept as a patch and extra files rather than a copy of the whole slave. The microphone's decoder (FDK) is downloaded at build time with a pinned hash, not committed; panels are not sold, users flash them.
2026-12-19: a saved headset is listened for 0.7 s in every 2.5 s, and not while the network is being joined.
2026-12-19: hardware push-to-talk tests run the talkback test setup on the Mac, not the faked-hardware demo, because the demo refuses talk. The panel looks for Relay on port 8080, so that setup's port was changed from 8000.
2026-12-19: for tests, start Relay with RELAY_LIVEKIT=/opt/homebrew/bin/livekit-server.
2026-12-19: Justin wants the panel's talk button to go to the intercom over LiveKit (issue 498), with Talkback only as an option.
2026-12-19: Justin approved downloading the library. The panel cannot drop to 5.5: its touch driver requires 6.1.
2026-12-20: merged the LiveKit intercom client for the 10.1" panel unfinished, at the user's request. On the board it boot-loops; the previous firmware was flashed back.

## Tried and ruled out
Original Bluetooth chip as an add-on: needs extra hardware on each panel.
Listening without a break: Wi-Fi joined the access point but never got an address, and later showed "Network not found" on the panel.
On 6.1, patching options one by one: after certificate, driver and camera settings, the video packages it drags in (and an old hash header) still fail. On 5.5.5 an empty test program builds (about 1 MB) with DTLS-SRTP on and one constant defined for the video scaler.
Flashing the first intercom build: "Could not reserve internal/DMA pool" at start-up. The build and the computer tests pass, so only a board shows it.

## Watch out
Relay sends panels no audio, only takes push to talk, so a headset can only hear a test sound until the server gains a stream. The radio image must be built (Docker, ESP-IDF 5.5.5) before the panel build or the settings page cannot offer it; CI does not build it yet.

In the code: firmware/relay-radio/build.sh, firmware/relay-display/components/relay_headset.
Also ask nothing of the radio before its link is up: the reply goes to the next caller and the hosted driver crashes (boot loop).

In the code: firmware/relay-display/components/relay_headset/src/headset.cpp.
"This panel may not talk" is not a firmware fault: tick the box in the panel's drawer on the Panels page.

In the code: RELAY_HOME is the talkback-test folder beside the repo (original config saved as config.json.before-panel); the checkbox is in app/static/admin.js renderDrawer.
The "not installed" message says to enter the path under Settings, but no page has that field.

In the code: find_binary in native/modules/intercom/src/supervisor.rs; binary_path exists only in settings.rs.
livekit/livekit 0.3.13 takes its signalling TLS trust only from the public certificate bundle (no custom or pinned certificate), and Relay serves the intercom only over its own HTTPS. It has no mute call, needs ESP-IDF 5.4 or later (6.x unstated), and keeps a path prefix in the server address.

In the code: the SDK's core/signaling.c; Relay's proxy is native/modules/intercom/src/rtcproxy.rs.
Only sound is needed, so the likely route is a copy of the library with its capture, playback and video layers replaced by the panel's own audio. Not tried.

In the code: livekit/livekit 0.3.13; spike projects /root/lk-spike and /root/lk-spike55 on desktop-3f.
The intercom has never run on hardware. Move large static buffers to PSRAM, or lower the reserved internal memory, and boot it on a board before calling it working.
In the code: intercom_client.cpp statics, CONFIG_SPIRAM_MALLOC_RESERVE_INTERNAL.
