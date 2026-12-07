---
title: "The new 10-inch panel moves to ESP-IDF 6.1 so it can use the maker's MIT touch driver; the CrowPanel stays frozen on 5.4"
author: Justin
date: 2026-12-07
branch: p4-jc8012-114
cost: { minutes: 2, tokens: 95957 }
id: l-2ebbcbe8
scope: repo
status: active
replaces: l-f4872a44
src: agent
touches:
  - firmware/relay-display/main/touch.cpp
  - firmware/relay-display/main/touch_format.h
  - firmware/relay-display/main/test_native.cpp
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/idf_component.yml
  - firmware/relay-display/main/CMakeLists.txt
  - AGENTS.md
  - firmware/relay-display/README.md
---

## Decided
Justin, 2026-12-07 (issue 114): new panel features are for the JC8012P4A1C, the CrowPanel is feature-frozen, all firmware is built and tested on desktop-3f, and the new board uses ESP-IDF 6.1 with the MIT touch driver from the component registry. The driver scales the controller's numbers and smooths them, so no calibration table of our own.
In the code: firmware/relay-display/main/idf_component.yml (guition-jc/esp_lcd_touch_gsl3680 0.1.0, esp_hosted 2.11.7 as in the maker's IDF 6 examples); desktop-3f has 5.4.4 at /root/esp/esp-idf and 6.1.1 at /root/esp/esp-idf-6.1; the emulator needs libsdl2, libpixman and libslirp installed first.

## Tried and ruled out
The maker's position filter (gsl_point_id.c) is GPL and this public repository has no licence. A copy of the controller program in git: its licence is unstated (the driver's NOTICE says MIT does not cover it), so it is only fetched at build time. Reading raw controller values and scaling them by the screen size: wrong, the sensor range is 896 by 1664.

## Watch out
Written before the first 6.1 compile and with no board on hand: nothing on the new panel is verified. The P4 reads its bootloader at 0x2000. Boards are on sale with both v1.x and v3.x silicon; the build is for 3.x. Others report touch dying after a warm restart.
