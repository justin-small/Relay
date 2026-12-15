---
title: Test Avantis features against Avantis Director offline before using the real desk
author: Justin
date: 2026-12-15
branch: signal-path-hops-931
cost: { minutes: 1, tokens: 1931 }
id: l-9621e468
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/settings.rs
---

## Decided
Director running offline (Run Offline, Avantis) serves MIDI on 51325 and AH-Net on 51321, so Relay can be tested end to end with no hardware. Checked 2026-12-14 with Director V2.03: names, colours, mutes, faders, sends, scene recall and show-file import all worked.

## Tried and ruled out
Leaving Relay's MIDI channel at its default of 1: the show loaded in Director used 12, and Relay said connected while hearing nothing.
Reading scene names from Director over AH-Net: it did not answer the scene-name request.

## Watch out
A local relay-mock can hold 127.0.0.1:51325, so point Relay at this Mac's LAN address instead.
Director echoes one client's MIDI to other clients and only sends AH-Net fader values when a fader moves.
Director segfaulted once while Relay was sending controls (in its MIDI settings handler); five repeats of the burst did not reproduce it.
A scene recall replaces Director's working state; press Undo Go straight after.
Never drive Director while it is connected to the live desk.

In the code: native/modules/audio_mixers/src/drivers.rs (AllenHeath), native/modules/audio_mixers/src/settings.rs (clean_desk, midi_channel default).
