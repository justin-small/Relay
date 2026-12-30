---
title: Bound RTL-SDR USB transfers on WSL and use the P4 ROM loader for USB-Serial/JTAG
author: Justin
date: 2026-12-30
branch: main
id: l-ca158bb0
scope: repo
status: active
src: agent
touches:
  - native/relay-rf/src/sdr.rs
  - firmware/relay-display/tools/build_windows.py
  - firmware/relay-display/main/touch.cpp
---

On the RTL2838/R820T via usbipd-win and Ubuntu 24.04, the 4.8 MB read in native/relay-rf/tests/hardware.rs failed four times even in isolation. Splitting only the USB transfers into 256 KiB chunks kept the full capture and timing assertions and passed. A concurrent second opener instead reports interface busy. Run the USB hardware tests serially.
For the JC8012P4A1C, changing Windows esptool 5.1.0 to 115200 still timed out after the stub started. The same cable worked with ESP-IDF 6.1.1's esptool in WSL via --no-stub. Use build_windows.py flash --dev --board guition-jc8012p4a1c --wsl-port /dev/ttyACM0 after attaching that panel in WSL. The default console mirrors logs to this port but receives input on UART. GSL3680 writes at 0xe0 still failed on two of three warm boots with a fixed two-tick delay, so do not remove bounded retries.
