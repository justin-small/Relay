---
title: "The 10-inch panel can read battery voltage but has no signal for external power, and ordinary Bluetooth headsets cannot work with its radio"
author: Justin
date: 2026-12-19
branch: main
cost: { minutes: 1, tokens: 1548 }
id: l-cf24ee62
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
---

## Decided
From the maker's schematic (not in the repository), 2026-12-19, before any code. Battery voltage reaches the P4 on an ADC pin through a divider, so a percentage can only be estimated from voltage. The power chip has no data link to the P4 and USB 5 V is not wired to a pin, so "on battery" has to be inferred from the voltage or needs an added wire. The C6 radio is Bluetooth LE only, so classic headsets cannot pair; LE Audio is not supported by Espressif on the C6.

In the code: GPIO52, 68K from BAT+ and 100K to ground (voltage = pin x 1.68); charger IP5306; board header firmware/relay-display/main/boards/jc8012p4a1c.h.

## Tried and ruled out
Nothing tried on a board. A community project (Surfndez/esp32-p4-c6-le-audio) replaces the C6 firmware to get LE Audio playback; its headset microphone is unverified and it was tested only on another board.

## Watch out
Voltage reads high while charging. Not measured on a panel.
