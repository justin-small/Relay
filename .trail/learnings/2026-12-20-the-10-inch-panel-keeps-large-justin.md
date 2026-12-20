---
title: The 10-inch panel keeps large static buffers in external RAM so the DMA pool can be reserved
author: Justin
date: 2026-12-20
branch: claude/epic-davinci-c3ec60
cost: { minutes: 31, tokens: 370708 }
id: l-6afc485c
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/components/relay_button/include/button_policy.h
  - firmware/relay-display/main/provision.cpp
  - firmware/relay-display/main/test_native.cpp
  - firmware/relay-display/main/button.cpp
  - firmware/relay-display/main/button.h
  - firmware/relay-display/main/main.cpp
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/intercom_client.cpp
  - firmware/relay-display/main/feeds.cpp
  - firmware/relay-display/sdkconfig.board.guition-jc8012p4a1c
---

## Decided
The panel reserves one large block of internal RAM for DMA at boot. When static buffers grew (intercom, feeds) that block no longer fitted and the panel boot-looped. Large buffers that are never DMA or interrupt targets now go to external RAM; the reserve was left as it was, because video needed it.
In the code: `EXT_RAM_BSS_ATTR` in feeds.cpp and intercom_client.cpp, `CONFIG_SPIRAM_ALLOW_BSS_SEG_EXTERNAL_MEMORY` with `CONFIG_SPIRAM_MALLOC_RESERVE_INTERNAL` in sdkconfig.board.guition-jc8012p4a1c.
The one button a person can reach on the 10-inch panel is wired only to the battery and power chip, not to the processor. Button features in firmware (off and on, setup network, factory reset) only answer the separate BOOT button on the board, so anything a user must be able to do needs an on-screen control.
In the code: SW1 goes to the IP5306 KEY pin in the maker's schematic (1_PWR.png in the unofficial Guition ESP32-P4 schematics repository on GitHub); BOOT is GPIO35, `button.cpp`.
The side button works as a hardware power button on battery: hold it to cut power, press it briefly to power up. Justin tried this on the panel. It is the battery chip's own behaviour, so no firmware is involved, and a screen tap cannot wake a panel switched off this way.
In the code: SW1 to the IP5306 KEY pin; the recovery notes in `firmware/relay-display/README.md` say so, and `firmware/relay-display/main/button.cpp` never sees it.

## Tried and ruled out
Deep sleep for "off": the ESP32-P4 wakes from it only on GPIO0-15 and BOOT is GPIO35, so off is a software restart into a loop that only reads the button.
Scanning 32 spare GPIOs with pull-ups while the user pressed it: nothing moved and the chip did not reset.
Trusting secondary descriptions of the chip, which said two quick presses turn it off and a long press only toggles a light: the panel turns off on a hold.

## Watch out
The BOOT button can be pressed from the computer over the board's CH340 USB port (not the USB-Serial/JTAG one): raising DTR alone pulls GPIO35 low. Never hold it 15 s that way, which is a factory reset.
Raising DTR on the CH340 port presses BOOT, not this button, so a passing bench test says nothing about what the user presses.
The on-screen Turn off is a different, software off that leaves the board powered.
