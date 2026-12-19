---
title: "The 10-inch panel's first boot needed the driver's default display clock and resending of dropped touch writes"
author: Justin
date: 2026-12-19
branch: main
cost: { minutes: 131, tokens: 1374541 }
id: l-f729792d
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/board_dsi_jd9365.cpp
  - firmware/relay-display/main/touch.cpp
  - firmware/relay-display/main/board_i2c.cpp
  - firmware/relay-display/README.md
  - firmware/relay-display/tools/build_windows.py
  - docs/mock-server.md
  - tests/test_mock_devices_live.py
  - tests/_live.py
  - native/modules/button_surface/src/settings.rs
  - firmware/relay-display/main/feed_format.h
---

## Decided
First bench run of the JC8012P4A1C (chip 3.2). Leave the DSI bus clock source unset so the driver picks it: ESP-IDF 6.1's default macro is the pre-3.0 one and aborts in a boot loop. The touch controller drops single writes while starting, so each write is resent; four of four boots then loaded it.
In the code: firmware/relay-display/main/board_dsi_jd9365.cpp, main/touch.cpp (gsl3680_tx_retry, replaces io->tx_param).
The build PC is on a different LAN from the panel, so relay-server and relay-mock run in its WSL and SSH forwards ports 8080, 8443 and 8096 on the Mac's LAN address. The panel finds it through an mDNS announcement made on the Mac.
In the code: native/relay-server/examples/relay-mock; on the Mac `dns-sd -R "Relay Demo" _relay-captions._tcp local 8080 name=RelayDemo`; the run script lives on desktop-3f at /root/relay-demo/demo.py.
For a demo Relay with a panel, run it in rehearsal mode as well as with the faked hardware. It publishes a scripted English transcript and its translation and lists the enabled language as live, so the panel offers it. No key or audio input is needed.
The Planning Center service feed, live and control, appears on a panel only after the operator sets that panel's service mode in Relay; it is off by default, so a fresh demo never shows it. The 10-inch panel's menu list was cutting everything past its limit (button pages, tallies, signage, alerts) once desks were offered, so its limit and the size of the message it reads were raised.
A small live preview on the panel is worth building (about 640 by 368 at 10 frames a second).
For live video on the 10-inch panel, send pictures already scaled and turned to the panel's own size and decode them in hardware straight to the screen. A 1080p source then plays at about 29 frames a second with about 60 ms delay.
Relay sends each video frame as a JPEG of the panel's whole portrait glass, already turned for that panel, over MJPEG; the panel's JPEG hardware decodes it straight into the back frame buffer and LVGL drawing is held back meanwhile. Video is the panel's only feed. The route has no sign-in (a panel has none), so an operator has to choose each source for panels.

## Tried and ruled out
Restarting the whole touch start-up up to five times: still failed about half the boots. Internal I2C pull-ups and holding INT high through reset: no difference.
Relying on the fake devices and services alone: the panel filled with everything else, but captions and translations stayed empty.
Looking for a firmware view that was left out of the new board: the new board has everything the old one has.
Blaming Wi-Fi or decoding for slow video: both had room to spare; composing and turning the picture in software is the cost.
Scaling and turning 1080p on the panel with its pixel hardware: too slow, about 16 a second with no network at all.
Drawing through the screen library: far too slow.
Small network defaults: the radio's power saving and tiny receive window held the rate down.
Scaling 1080p on the panel reached about 16 fps. Large frames are limited by the 2.4 GHz link (about 9 Mbit/s).

## Watch out
The maker's factory firmware loads the same controller fine, so a failure is not the hardware. The C6 co-processor runs esp_hosted 2.3.0 against a 2.11 host and logs a version warning. Two build_windows.py runs at once break each other: both write /tmp/relay-sync.sh in WSL.
Linux builds need CC=clang-21 CXX=clang++-21, the default clang 18 fails in webrtc-sys. Relay refuses the forwarded address until it is listed in security.allowed_hosts. A panel shows only one screen of options until a Relay offers the rest. Opening the serial port restarts the panel.
Rehearsal mode refuses to start real captioning, skips scheduled starts and makes automation only say what it would do. Never leave it on for a real event.

In the code: `RELAY_DEMO=1`; `native/relay-captions/src/demo.rs`; `api_targets` in `native/relay-captions/src/engine.rs`.
Typed console commands get no reply over the panel's USB cable, and opening the port resets the board.

In the code: `service_mode` on the panel; `kFeedOptionsMax`, `kCaptionTargetsMax`; `docs/panel-video-preview-spike.md`.
Raising network buffers without reserving more DMA memory crashed the radio driver and restarted the panel. Wi-Fi tops out near 9 Mbit/s, so busy pictures must be compressed harder.

In the code: `docs/panel-video-preview-spike.md` lists the settings.
The development build's per-packet trace holds video to a few frames a second, so the view turns it off while it plays. A frame limiter set to exactly the source's rate drops early frames, so the panel limit is slightly above 30. The 10-inch panel's large TCP window needs the Wi-Fi buffers in external memory or esp_hosted asserts.
In the code: native/modules/ndi/src/viewer.rs, firmware/relay-display/main/video_view.cpp, sdkconfig.board.guition-jc8012p4a1c.
