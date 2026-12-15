---
title: "Test Avantis control against offline Director by comparing its state file, not by reading its screen"
author: Justin
date: 2026-12-15
branch: signal-path-hops-931
cost: { minutes: 47, tokens: 419799 }
id: l-e1eab252
scope: repo
status: active
replaces: l-9621e468
src: agent
touches:
  - native/modules/audio_mixers/src/showfile.rs
  - native/modules/audio_mixers/tests/showfile.rs
  - native/modules/audio_mixers/src/models.rs
  - native/modules/audio_mixers/src/ah.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/settings.rs
  - native/modules/audio_mixers/src/service.rs
  - native/modules/audio_mixers/src/mirror.rs
  - app/modules/audio_mixers/static/audio_mixers.js
  - app/modules/audio_mixers/static/audio_mixers.css
---

## Decided
Justin, 2026-12-14: cover as much Avantis control as possible and test it against Avantis Director offline. Never drive Director while it is connected to the live desk.
Writes are proved by copying Director's state file before and after one message and comparing bytes: assigns, sends, levels, mutes and preamps each change their own bytes. Names and colours can be read back over MIDI.
Relay offers every strip the published protocol addresses, plus preamp gain, pad and 48V, which the published V1.10 document does not list (bytes from dlive-midi-tools).
## Tried and ruled out
Reading the Director window with computer use: its accessibility tree is so slow that Director stops serving MIDI for minutes and refuses clicks.
No GitHub project was found that describes testing with Director offline.
## Watch out
Director listens on port 51325 on every address, so the live mixer test fails on this machine while it is open.
Director transmits no assignments or send levels, so Relay cannot show them. A group's send to an aux does nothing. Unconfigured strips never answer a name ask.
In the code: state file ~/Library/Application Support/AllenAndHeath/AllenHeath/AvantisV2.03/Data/Director/SRAM/Audio Core SRAM (about 516640 + 8 = local socket 1 gain/pad). Official protocol: https://www.allen-heath.com/content/uploads/2023/05/Avantis-MIDI-TCP-Protocol-V1.0.pdf (base channel 12 by default). Strips and bytes: native/modules/audio_mixers/src/models.rs, ah.rs.
