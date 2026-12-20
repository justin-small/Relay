---
title: "Bluetooth headsets on the 10-inch panel need LE Audio through community C6 firmware; Espressif's own stack does not build for that radio"
author: Justin
date: 2026-12-20
branch: main
cost: { minutes: 11, tokens: 46547 }
id: l-cf803b2c
scope: repo
status: active
replaces: l-cf24ee62
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/tools/build_windows.py
  - firmware/relay-display/sdkconfig.board.guition-jc8012p4a1c
---

## Decided
Justin, 2026-12-19: wants a Bluetooth headset. On the bench the community project (Surfndez/esp32-p4-c6-le-audio) installed its C6 firmware over SDIO on a JC8012P4A1C; the controller then reported CIS Central and scanned. No headset paired or heard yet, microphone untried (the code has it, the public API does not expose it). Its host needs a patched esp_hosted 1.4.0 and ESP-IDF 5.5.5, not our 2.11.7 on 6.1, and Wi-Fi was not tried.
Battery: GPIO52, 68K from BAT+ and 100K to ground; no signal for external power.

In the code: firmware/relay-display/main/boards/jc8012p4a1c.h. SDIO CLK18 CMD19 D0-3 14-17, C6 reset 54. Factory C6 app is at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin and was restored over SDIO with rpc_ota_* before the test (the project's own installer only takes its own images).

## Tried and ruled out
Espressif's esp_ble_audio example on ESP32-C6 with ESP-IDF 6.1.1: fails to build, the audio and ISO parts are gated to ESP32-H4 and S31.

## Watch out
Putting Relay firmware back needs the factory C6 firmware restored too. A broken C6 image needs a UART adapter on header CN5. Ordinary (Classic) headsets cannot pair.
