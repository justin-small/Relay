---
title: Keep the Guition speaker powered when push-to-talk releases the mic
author: Codex
date: 2026-12-31
branch: main
id: l-91776fcc
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/talk_mic.cpp
---

The Guition's microphone and speaker have separate esp_codec_dev handles sharing one ES8311. With the driver's default disable_when_closed, esp_codec_dev_close(s_mic) disables the shared codec, powers down the speaker amplifier and clears DAC register 0x32 even though the speaker handle still reports open. Once playback opens, stop only the input stream when releasing Talk. Test the same received tone before and after Talk. At the panel's 70% setting, esp_codec_dev's stock -15 dB curve plus 3.6 dB hardware compensation attenuated the DAC by 11.5 dB. The panel-specific curve reads back 0xbf (unity) on the physical board.
