---
title: "AirPods pair with the 10-inch panel over Classic after a one-line retry fix, but no sound yet and its radio gives no headset microphone"
author: Justin
date: 2026-12-20
branch: main
cost: { minutes: 1, tokens: 9264 }
id: l-450216b7
scope: repo
status: active
replaces: l-8cf506e4
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
---

## Decided
2026-12-19, bench on a JC8012P4A1C with ernimen7/esp32-p4-c6-le-audio 0.2.1. AirPods Pro refused our IO capability request with error 0x14; retrying it like error 0x24 (btc_lmp.cpp) let pairing finish. The audio channel then did not open within 12 s, so nothing has played. That project has no microphone.
An original ESP32 (not C6 or P4) has real Classic, and digitaldanis/esp32-adapter reports AirPods microphone over HFP with it on Linux; so two-way talk likely needs an added ESP32 board. Untested here.
Battery: GPIO52, 68K from BAT+ and 100K to ground; no signal for external power.

In the code: firmware/relay-display/main/boards/jc8012p4a1c.h. SDIO CLK18 CMD19 D0-3 14-17, C6 reset 54. Factory C6 app is at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin. Test sources are on the build PC under /root/le-audio-test.

## Tried and ruled out
Espressif's esp_ble_audio on C6 with ESP-IDF 6.1.1 does not build. Pairing AirPods over LE: no answer.

## Watch out
Putting Relay back needs the factory C6 firmware too. Wi-Fi not tried.
