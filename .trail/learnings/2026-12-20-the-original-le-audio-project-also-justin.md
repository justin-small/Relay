---
title: "The original LE Audio project also plays Classic Bluetooth on the 10-inch panel, but playback only with no headset microphone"
author: Justin
date: 2026-12-20
branch: main
cost: { minutes: 8, tokens: 33979 }
id: l-8cf506e4
scope: repo
status: active
replaces: l-cf803b2c
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
---

## Decided
2026-12-19. Use ernimen7/esp32-p4-c6-le-audio (0.2.1, C6 firmware 1.5.4), not the older Surfndez copy, which lacks Classic. It adds experimental Classic A2DP over the C6 radio. On a JC8012P4A1C it installed and reported Classic support; AirPods have not yet connected or played. Its README says no microphone, so it cannot serve talkback.
Battery: GPIO52, 68K from BAT+ and 100K to ground; no signal for external power.

In the code: firmware/relay-display/main/boards/jc8012p4a1c.h. SDIO CLK18 CMD19 D0-3 14-17, C6 reset 54. Factory C6 app is at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin, restored over SDIO with rpc_ota_*. Needs patched esp_hosted 1.4.0 and ESP-IDF 5.5.5.

## Tried and ruled out
Espressif's esp_ble_audio example on ESP32-C6 with ESP-IDF 6.1.1 does not build. Pairing AirPods over LE: no answer.

## Watch out
I first concluded Classic headsets could never pair, from the older copy and the chip's datasheet. Putting Relay back needs the factory C6 firmware too. Wi-Fi not tried.
