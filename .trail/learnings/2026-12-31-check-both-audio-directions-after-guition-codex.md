---
title: Check both audio directions after Guition intercom connects
author: Codex
date: 2026-12-31
branch: main
id: l-3410f8d9
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/intercom_client.cpp
  - firmware/relay-display/main/talk_mic.cpp
  - firmware/relay-display/components/relay_livekit/core/peer.c
  - native/modules/intercom/src/rtcproxy.rs
---

On the JC8012P4A1C with four panes (#1269), a listener count only proved the control socket. After mbedTLS moved to PSRAM, LiveKit returned 401 because rtcproxy::connect dropped the panel's bearer header. Forwarding it exposed a second 25,600-byte internal stack allocation for the subscriber. Even after both peers connected, talk_mic.cpp first allocated the duplex DMA rings when another station actually spoke. At that point the board reported about 45 KB internal free but only 6 KB DMA-capable. Check the DMA line during the first incoming audio and compare free/largest blocks at the same reconnect stage.
