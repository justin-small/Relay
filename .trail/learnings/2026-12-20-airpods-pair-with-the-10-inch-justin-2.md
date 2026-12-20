---
title: "AirPods pair with the 10-inch panel but never open the audio channel, so nothing has played yet"
author: Justin
date: 2026-12-20
branch: main
cost: { minutes: 2, tokens: 11326 }
id: l-4c6934aa
scope: repo
status: active
replaces: l-450216b7
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
---

## Decided
2026-12-19, bench on a JC8012P4A1C with ernimen7/esp32-p4-c6-le-audio 0.2.1 plus a retry on IO capability error 0x14 (btc_lmp.cpp). Pairing and the SDP exchange complete; the AirPods answer the audio (AVDTP) channel request "pending, authentication pending" and never finish, even given 30 s. A saved key was then refused (PIN or key missing). No microphone in that project; an original ESP32 add-on board is the likely route (digitaldanis/esp32-adapter reports AirPods mic on Linux), untested here.
Battery: GPIO52, 68K from BAT+ and 100K to ground; no signal for external power.

In the code: firmware/relay-display/main/boards/jc8012p4a1c.h. SDIO CLK18 CMD19 D0-3 14-17, C6 reset 54. Factory C6 app at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin. Test sources on the build PC under /root/le-audio-test.

## Tried and ruled out
Espressif's esp_ble_audio on C6 (ESP-IDF 6.1.1) does not build. Pairing AirPods over LE: no answer. Waiting longer for the audio channel.

## Watch out
Putting Relay back needs the factory C6 firmware too. Wi-Fi not tried.
