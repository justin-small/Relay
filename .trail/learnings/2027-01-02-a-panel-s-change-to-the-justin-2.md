---
title: "A panel's change to the sound desk waits for its own reading, and a pane turned to another desk drops everything of the old one"
author: Justin
date: 2027-01-02
branch: feat/guition-mixer-pairing
cost: { minutes: 27, tokens: 77897 }
id: l-3a3a1b3e
scope: repo
status: active
replaces: l-8acec893
src: agent
touches:
  - firmware/relay-display/main/mixer_client.cpp
  - firmware/relay-display/main/intercom_client.cpp
  - firmware/relay-display/main/diag.cpp
  - firmware/relay-display/components/relay_headset/src/headset.cpp
  - firmware/relay-display/components/relay_headset/src/btc_host.cpp
---

## Decided
The 10-inch panel reads the sends and the channel every few seconds, one TLS request at a time. A change made by the person at the panel now waits for such a reading instead of being refused, because taps on the sends screen were lost whenever one was under way. When the pane turns to another desk, the old desk's stream ends and every answer still on its way is ignored: before that, the faders on show kept controlling the desk chosen before.

## Tried and ruled out
Blaming the panel for reads that timed out after 5 seconds on the bench. The SSH tunnel carrying a made-up Relay to the panel's network froze for about 10 seconds every minute or two. Over four minutes, 926 handshakes made directly with Relay took at most 12 ms while the tunnel froze with no panel involved. Screenshots over Wi-Fi and the Bluetooth check were not the cause either.

## Watch out
A 45-second check of the tunnel looked fine, so time a bench link for minutes and log both ends before blaming the panel. A pane that shows one feed of a kind is not rebuilt when only its pick changes, so a view that controls something must compare the pick. A drag stops at -60 dB and never turns a send off. Tested against fake desks only, never a real Avantis.

In the code: firmware/relay-display/main/mixer_client.cpp (s_change, s_read, s_turn), caption_view.cpp (talk_lane).
