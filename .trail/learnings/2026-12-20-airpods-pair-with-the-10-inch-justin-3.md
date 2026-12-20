---
title: "AirPods pair with the 10-inch panel but never open the audio channel, and asking for a lasting bond did not help"
author: Justin
date: 2026-12-20
branch: main
cost: { minutes: 79, tokens: 520753 }
id: l-5abae53d
scope: repo
status: active
replaces: l-4c6934aa
src: agent
touches:
  - firmware/relay-display/main/boards/jc8012p4a1c.h
  - firmware/relay-display/main/idf_component.yml
---

## Decided
2026-12-19, bench on a JC8012P4A1C with ernimen7/esp32-p4-c6-le-audio 0.2.1. Pairing and SDP complete; the AirPods answer the audio (AVDTP) channel request "pending, authentication pending" and never finish, then refuse the saved key (PIN or key missing). No microphone in that project; an original ESP32 add-on board is the likely route (digitaldanis/esp32-adapter reports AirPods mic on Linux), untested.
Battery: GPIO52, 68K from BAT+ and 100K to ground; no signal for external power.

In the code: firmware/relay-display/main/boards/jc8012p4a1c.h. SDIO CLK18 CMD19 D0-3 14-17, C6 reset 54. Factory C6 app at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin. Test sources on the build PC under /root/le-audio-test.
Justin, 2026-12-19: keep going until AirPods work on the panel; do not give up on the built-in radio.
sln-jack/airpods (MIT, Linux) gets the AirPods microphone over the AACP channel (L2CAP PSM 0x1001, message 0x58, AAC-ELD frames), not over the headset profile. The panel's soft radio carries L2CAP, so this is a path to two-way talk. Not tried on the panel.

In the code: src/audio/mod.rs (START, STOP, frames) and src/l2cap/mod.rs of that repo; panel pins in firmware/relay-display/main/boards/jc8012p4a1c.h.
Justin, 2026-12-19: keep going until AirPods work on the built-in radio. Confirmed by ear: a tone played. What it took, on ernimen7/esp32-p4-c6-le-audio 0.2.1: retry the IO capability request on error 0x14, ask for general bonding (auth_req 0x04), and delay our encryption start until the AirPods' own authentication has been answered (btc_lmp.cpp). SBC 44.1 kHz at bitpool 18, some packets dropped. After a restart the AirPods refused the saved key.
Microphone next: sln-jack/airpods (MIT) gets it over L2CAP PSM 0x1001 (message 0x58, AAC-ELD), being tried on the panel, not yet proven. An AAC-ELD decoder's licence must be checked before shipping.

In the code: panel pins in firmware/relay-display/main/boards/jc8012p4a1c.h; test sources on the build PC under /root/le-audio-test/upstream, uncommitted. Flash only 0x10000 to keep the panel's stored pairing.
Justin, 2026-12-19: keep going until AirPods work. Playback confirmed by ear (tone). Microphone over Apple's control channel (L2CAP PSM 0x1001, sln-jack/airpods) works but unusable: Justin heard himself, very garbled.
Measured on the C6 Soft-BR radio: about 1.3 audio packets a second with default polling (24 slots), 3.5 with polling every 4 slots; 33 a second are needed. About 270 good receptions a second, one-slot basic-rate only, which is below the roughly 12 kB/s the stream needs even if every one were full.
Playback needs: retry IO capability on error 0x14, general bonding, and wait for the AirPods' own authentication before starting encryption. Saved key reconnects only sometimes.

In the code: panel pins in firmware/relay-display/main/boards/jc8012p4a1c.h; test sources uncommitted on the build PC under /root/le-audio-test/upstream. Flash only 0x10000 to keep the stored pairing. AAC-ELD decodes with libfdk-aac (ASC F8 E6 30 00, 64 kHz, 480 samples a frame); check its licence before shipping.
Justin, 2026-12-19: keep going until AirPods work. The C6 soft radio captured only 46 bytes because the community firmware picks an address whose LAP[13:6] is 46; choosing 220, accepting 3-slot packets and widening the two receive windows that hear our own address took the AirPods microphone from about 3 packets a second to all of them (759 in order, none lost, 22.8 s decoded without errors). This replaces the earlier conclusion that the built-in radio is too slow.
Playback needs: retry IO capability on error 0x14, general bonding, wait for the AirPods' own authentication before starting encryption. Microphone: Apple's control channel, L2CAP PSM 0x1001 (sln-jack/airpods, librepods).

In the code: panel pins in firmware/relay-display/main/boards/jc8012p4a1c.h; test sources uncommitted on the build PC under /root/le-audio-test/upstream (br_ll/br_engine.c, br_hop.c, btc_lmp.cpp, btc_l2cap_avdtp.cpp). C6 firmware 1.5.6; bump coprocessor_fw_version.txt and touch c6_firmware/CMakeLists.txt or the old version stays. Changing the address means pairing again. Decode: libfdk-aac, ASC F8 E6 30 00, 64 kHz, 480 samples a frame; check its licence before shipping. Battery: GPIO52, 68K from BAT+ and 100K to ground.
Justin, 2026-12-19: keep going until AirPods work. Confirmed: playback and microphone together (1019 microphone packets in order, none lost, about 30 s, no dropped audio frames) and Justin heard himself clearly. The panel's soft radio first captured only 46 bytes (LAP[13:6] of its own address); 220, 3-slot packets and wider receive windows fixed that.
Recipe: stop playback, send the microphone start on L2CAP PSM 0x1001, then start playback again.
Still broken: reconnect. Every apparent success with a saved key was really a fresh pairing while the AirPods were in pairing mode; our authentication request is always refused with 0x06 (key missing), and outside pairing mode new pairing is refused 0x18.

In the code: panel pins in firmware/relay-display/main/boards/jc8012p4a1c.h; test sources uncommitted on the build PC under /root/le-audio-test/upstream. C6 firmware 1.5.6. Decode: libfdk-aac, ASC F8 E6 30 00, 64 kHz; check its licence. Battery: GPIO52, 68K from BAT+ and 100K to ground.
Justin, 2026-12-19: try both reconnect ideas (AirPods calling the panel, Secure Connections), switchable by command. Test firmware takes serial commands: call on, call off, pair, status.
Earlier same day, confirmed: AirPods play and record at once on the panel after the radio's receive length went from 46 to 220 bytes; 1019 microphone packets in order.
The C6 radio code is call-only (central). Added detection of being called (page scan listen), not the answering side. Listener runs; 1 hit in about 6500 windows with nobody calling; not yet proven with a real caller.

In the code: build PC /root/le-audio-test/upstream (uncommitted), C6 firmware 1.5.7, vendor command 0x2B; pins in firmware/relay-display/main/boards/jc8012p4a1c.h. Reconnect still refused 0x06 (key missing).
Justin, 2026-12-19: try both reconnect ideas, switchable by command. Result of the listening check after pairing, with Justin cycling the case: repeated bursts of calls to the panel's own address (about 2500 detections, bursts roughly every 26 s; 1 in 6500 windows before pairing). So the AirPods remember the panel and try to reconnect by calling it.
Panel-initiated reconnect with the saved key is still refused 0x06 (key missing).
Confirmed earlier: playback and microphone together after the receive length went from 46 to 220 bytes.

In the code: build PC /root/le-audio-test/upstream (uncommitted), C6 firmware 1.5.7, vendor command 0x2B (listen); serial commands call on, call off, pair, status; pins in firmware/relay-display/main/boards/jc8012p4a1c.h.
Justin, 2026-12-19: heard the reconnect tone. After pairing, the panel listens for the AirPods calling its address; on a burst it pages them and waits up to 5 s for their authentication request before sending its own. Saved key accepted and audio stream opened. This replaces the earlier plan to build the answering side.
The disconnect after the test tone made the AirPods chime repeatedly (heard by Justin); test firmware now stays connected.
Also confirmed: playback and microphone together after the receive length went from 46 to 220 bytes.

In the code: build PC /root/le-audio-test/upstream (uncommitted): btc_lmp.cpp auth_wait, br_engine.c listen (vendor command 0x2B), test main.c. C6 firmware 1.5.7. Pins in firmware/relay-display/main/boards/jc8012p4a1c.h.
Justin, 2026-12-19: reconnect tone heard; panel log shows a saved-key reconnect right after the panel restarted. The panel listens for the AirPods calling its address, pages them, and waits up to 5 s for their authentication before sending its own. No answering side needed.
Test firmware stays connected and keeps the microphone off until the serial command mic on (mic off stops it); other commands: call on, call off, pair, status.
Playback and microphone together work after the receive length went from 46 to 220 bytes.

In the code: build PC /root/le-audio-test/upstream (uncommitted). C6 firmware 1.5.7. Pins in firmware/relay-display/main/boards/jc8012p4a1c.h.
Justin, 2026-12-19: check Wi-Fi alongside AirPods, then move it into Relay's firmware.
ernimen7/esp32-p4-c6-le-audio is MIT (keep its LICENSE and NOTICE). Its host side uses a patched esp_hosted 1.4.0 on ESP-IDF 5.5.5; Relay's P4 build uses esp_hosted 2.11.7 on IDF 6.1.1. So the port means moving the soft radio into the 2.11.7 C6 firmware and host, not copying the folders. Not started.
Confirmed earlier: playback plus microphone, and reconnect with the saved key including after restart.

In the code: firmware/relay-display/main/idf_component.yml; test sources uncommitted on the build PC under /root/le-audio-test/upstream (bench commands wifi NAME,PASSWORD, mic on/off, call on/off).
Justin, 2026-12-19: Wi-Fi check before moving AirPods support into Relay. About 40 s of microphone while pinging the router at about 50 KB/s each way: 1323 audio packets, 0 lost; 1977 pings, 0 lost. ESP32-P4 with C6 co-processor, test build.

In the code: test bench on the build PC under /root/le-audio-test/upstream (uncommitted), command wifi NAME,PASSWORD, STATS line every 5 s.
Justin, 2026-12-19: start porting AirPods support into Relay. The Classic radio was moved into the stock esp_hosted 2.11.7 C6 slave, keeping ESP-IDF 5.5.5 for the C6 because the hook depends on that controller library. It needs one replaced controller function (r_ble_lll_sched_pop_executed_sch); LE Audio is left out. Build and hook verification pass; the radio library's host tests pass. Never run on hardware.

In the code: build PC /root/le-audio-test/port/relay (uncommitted). Changes: br_ll/, br_c6*, cis_stub.c (trace stub), headers from cis_ll, slave_bt.c hooks (br_c6_init in enable_bluetooth), cmake/ble_hooks.*, CONFIG_ESP_HOSTED_DEFAULT_TASK_PRIORITY. network_adapter.bin 0x132310 bytes.
Justin, 2026-12-19: do both the radio safety net and the panel-side port. The upstream rollback guard is in the 2.11.7 C6 slave. The panel side runs on unpatched esp_hosted 2.11.7 and ESP-IDF 6.1.1 through one adapter file giving raw HCI and starting the co-processor controller. Builds and host tests pass. Never run on hardware.

In the code: build PC /root/le-audio-test/port (uncommitted): relay/ (C6), p4/ (component p4_bt_classic, src/btc_hosted.c, test program p4/test).
Justin, 2026-12-19: install the 2.11.7 radio firmware and the test program on the plugged-in panel. Over-the-air install from the P4 succeeded; the C6 came back as 2.11.7, Soft-BR available, saved AirPods pairing read, call listening running. Audio on it not yet tested.

In the code: build PC /root/le-audio-test/port/p4/test (serial commands c6 version, c6 update, wifi NAME,PASSWORD). Mac copy ~/relay-panel-backup/port.
Justin, 2026-12-19: asked for a decoder that can legally ship in Relay, which is sold. Not yet chosen. AirPods microphone audio is AAC-ELD, covered by the Via LA AAC pool whichever decoder is used (fee page: via-la.com/licensing-2/aac). libfdk-aac may be redistributed under its own terms but grants no patent rights; it is fixed-point and already proven. FFmpeg's native decoder (LGPL, float) produced matching audio on the recorded mic data. Espressif's codec library has no ELD.
Justin, 2026-12-19: "use fdk", chosen over FFmpeg (LGPL, float) and over using the panel's own microphone to avoid AAC. The Via LA AAC patent licence is needed before the product is sold; FDK's licence text must ship and its source be offered.
Justin, 2026-12-19: asked for a deeper search for an alternative to paying for AAC. Not yet chosen. Options found: (1) add an original ESP32 running the standard headset voice profile (mSBC), works beyond AirPods; github.com/digitaldanis/esp32-adapter reports AirPods microphone working that way from a Linux host; (2) libxaac (Apache-2.0, decodes AAC-ELD 480) replaces FDK but not the patent licence, and lists no RISC-V build; (3) use the panel's own microphone.
Justin, 2026-12-19, correcting advice that assumed panels are sold: "im not selling these panels. person would buy them themselves and then install the firmware on it". Weigh hardware add-ons and per-unit costs with that in mind: an extra chip would have to be bought and wired by each person, so the AirPods microphone stays on the existing board with FDK.
Justin, 2026-12-19: "Yes, download it" (FDK 2.0.3 from Debian). Decoder-only build on the ESP32-P4: 800 recorded frames, 0 bad, hash equal to the PC's; 457 us average, 700 us max per 7.5 ms frame; about 490 KB heap; about 43 KB stack.

In the code: build PC /root/le-audio-test/port/p4/fdk_dec and test/main/mic_decode.c (uncommitted); source archive in /root/le-audio-test/fdk-download.

## Tried and ruled out
Retrying IO capability on error 0x14 (got pairing through, not audio). Waiting 30 s for the channel. Asking for general bonding instead of dedicated (btc_lmp.cpp local_iocap). Espressif's esp_ble_audio on C6 does not build. Pairing over LE: no answer.
Longer waits, general bonding alone. Espressif's LE Audio on C6 does not build. Pairing over LE: no answer.
Longer waits, general bonding alone, Espressif LE Audio on C6 (does not build), LE pairing (no answer), faster polling (helps, not nearly enough).
Longer waits, general bonding alone, Espressif LE Audio on C6 (does not build), LE pairing, faster polling alone.
General bonding alone, Espressif LE Audio on C6, LE pairing, faster polling alone. A web search found no report matching the AirPods not keeping the key.
Secure Connections not started: needs P-256 and AES-CCM in the radio, benefit unknown.
Sending our authentication first on reconnect (key missing 0x06), with or without the AirPods calling.
Sending our authentication first on reconnect (key missing 0x06).
Patching esp_hosted 2.11.7: not needed. GCC 15 gives extern "C" variables inside an anonymous namespace internal linkage, so the bench counters had to move out.
Talking to the old 1.4.x-based radio image from a 2.11.7 host for Bluetooth: the controller-start request times out (version and OTA calls do work, so the upgrade path is fine).
FFmpeg's LATM path for ELD (6.1 and 9.1) fails with "invalid frame"; a CAF file with the codec config decodes fine.
Repos for music receivers on ESP32 (no microphone), off-the-shelf audio modules (no gateway role confirmed), voice links on the C6 radio (none found).

## Watch out
Putting Relay back needs the factory C6 firmware too. Wi-Fi not tried. No other headphone model has been tried here.
AAC-ELD needs a decoder; that repo uses libfdk-aac, whose licence must be checked before it goes into a product that is sold. The earlier conclusion that the built-in radio can give no microphone came from the audio project's feature list and may be wrong.
Putting Relay back needs the factory C6 firmware too (app at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin). Wi-Fi not tried.
Not tried: the standard headset (hands-free) profile, which this radio stack lacks. An add-on classic ESP32 for the headset side is untested here. Putting Relay back needs the factory C6 firmware too (app at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin). Wi-Fi alongside not tried.
A widened capture with the first poll's window left at 500 us gives connection failure 0x3E. Saved key still refused after a restart. Wi-Fi alongside not tried. Putting Relay back needs the factory C6 firmware too (app at offset 0x10000 of the maker's JC-C6-slave_v2.3.2.bin).
Not tried: Secure Connections, page scan so the AirPods can call the panel, Wi-Fi alongside. Putting Relay back needs the factory C6 firmware too.
Secure Connections needs P-256 and AES-CCM in the radio; not started. Putting Relay back needs the factory C6 firmware.
The answering (peripheral) side of the radio does not exist: ID reply, FHS receive, following the caller's clock and hopping. Putting Relay back needs the factory C6 firmware.
One successful reconnect so far; repeat it and try after a panel restart. Putting Relay back needs the factory C6 firmware. Wi-Fi alongside not tried.
Automatic microphone start after connect likely caused the extra chime Justin heard (not confirmed). Wi-Fi alongside not tried. Putting Relay back needs the factory C6 firmware.
Wi-Fi alongside the microphone is not measured yet. libfdk-aac licence for the microphone decoder still needs checking.
Short run, light traffic, one network. Not tried with Relay's video feed or heavy traffic, and playback was not running during it. Repeat after the port into Relay's firmware (different esp_hosted version).
The upstream fw_guard (rollback of a bad C6 image after OTA) is not ported: add rollback protection before this image is installed on a panel with no access to the C6 pins. The P4 side still targets esp_hosted 1.4.0.
Upstream host tests had never been run against the AirPods fixes and failed: the delayed encryption needs ticks, and peers are now allowed 3-slot packets (220-byte capture), so those two expectations were changed in the test. The guard confirms a new radio image only once Wi-Fi is connected and Bluetooth is enabled; otherwise it rolls back after 10 minutes. The test program cannot yet install the C6 image.
The OTA activate request reports a timeout although the new image boots. The new image stays on trial until Wi-Fi is connected for a minute; rollback itself has not been seen on hardware.
No royalty-free route for the AirPods microphone as built: the standard hands-free voice link would need SCO, which the radio code lacks. Using the panel's own microphone avoids AAC altogether. Neither decoder has been run on the P4.
The patent licence has not been obtained and no lawyer has checked it. FDK has not been run on the P4 yet.
Option 1 is untested here; free pins and wiring on the 10-inch panel not checked.
The firmware still distributes an AAC decoder; whether that needs a Via LA patent licence when no hardware is sold is unanswered (a question for a lawyer).
A 24 KB task stack overflows and boot-loops the panel; use 64 KB. Licence text (NOTICE) must ship and the source be offered.
