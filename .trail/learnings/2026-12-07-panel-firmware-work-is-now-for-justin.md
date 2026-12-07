---
title: Panel firmware work is now for the Guition 10-inch P4 board; the CrowPanel is frozen and everything is built on desktop-3f
author: Justin
date: 2026-12-07
branch: p4-jc8012-114
cost: { minutes: 21, tokens: 461993 }
id: l-f4872a44
scope: repo
status: active
replaces: l-4a0e2868
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c_gsl3680_fw.h
  - firmware/relay-display/main/boards/jc8012p4a1c_init.c
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/sdkconfig.board.guition-jc8012p4a1c
  - firmware/relay-display/main/provision.cpp
  - firmware/relay-display/main/ui_scale.h
  - firmware/relay-display/main/config.h
  - firmware/relay-display/main/Kconfig.projbuild
  - firmware/relay-display/main/CMakeLists.txt
  - firmware/relay-display/main/idf_component.yml
---

## Decided
Justin, 2026-12-07 (issue 114): new panel features are for the JC8012P4A1C. The CrowPanel is feature-frozen unless stated otherwise. All firmware work is compiled and tested on desktop-3f. The Waveshare P4 groundwork was replaced by this board.
In the code: `build.sh --board guition-jc8012p4a1c`; `ssh relay-win`, WSL Ubuntu-24.04 as root, ESP-IDF 5.4.4 in /root/esp/esp-idf. The emulator needs libsdl2-2.0-0, libpixman-1-0 and libslirp0 installed before `idf_tools.py install qemu-xtensa`, or the install removes itself.

## Tried and ruled out
Taking the maker's touch position filter (gsl_point_id.c): it is GPL and this public repository has no licence, so touch positions are the controller's raw ones until calibrated on a bench.

## Watch out
The P4 reads its bootloader at 0x2000, not 0x0; Relay's USB image check has to allow for the chip. A release image is unsigned and stops at start-up if flashed; bench boards get `--dev`. The GSL3680 firmware table from the maker states no licence. The serial board seen on desktop-3f's COM6 on 2026-12-07 was the old CrowPanel.
