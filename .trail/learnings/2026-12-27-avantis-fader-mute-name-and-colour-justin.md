---
title: "Avantis fader, mute, name and colour control is proved on a live desk; sends, assignments and preamps are not, because the desk cannot say how to put them back"
author: Justin
date: 2026-12-27
branch: fix/udp-desk-lost-replies
cost: { minutes: 8, tokens: 167273 }
id: l-abd2d064
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/ah.rs
  - native/modules/audio_mixers/src/service.rs
---

## Decided
On 2026-12-27 Justin allowed control tests on one input of the live Avantis, with no scene recall and the channel put back afterwards. Relay's fader, mute, name and colour orders each reached the desk, confirmed on separate connections. Changes made by hand on the desk (fader, mute, name) reached Relay too, and Relay reconnected after both links were dropped.
Sends, assignments, preamp gain, pad and 48V were left out: the desk does not report them, so they cannot be restored. Someone must note them at the desk first.
## Tried and ruled out
Trusting Relay's own page as proof was avoided: a separate listener and a new AH-Net session read the desk instead.
A first run seemed to show mute, name and colour failing. The test listener had stopped after five quiet seconds; the desk and Relay were fine.
## Watch out
The desk cannot be asked for a mute. It announced a mute order on the other connection, but whether it does so when nothing changes is not known, so the starting mute state stays uncertain.
With AH-Net on, input faders are read at connect; without it they are unknown until moved.
Faders set over MIDI land up to about 0.25 dB off (-20 read back as -20.24).
Not tried: other strips, scene changes, a whole service.
In the code: native/modules/audio_mixers/src/ah.rs (mute, fader, name, colour, ahnet_fader). MIDI over TCP port 51325, AH-Net port 51321. A Python socket made with create_connection(addr, 5) keeps the 5 s timeout for recv; call settimeout(None).
