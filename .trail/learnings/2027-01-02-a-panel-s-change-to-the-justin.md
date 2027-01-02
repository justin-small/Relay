---
title: "A panel's change to the sound desk waits for its own reading, and a pane turned to another desk drops everything of the old one"
author: Justin
date: 2027-01-02
branch: feat/guition-mixer-pairing
cost: { minutes: 176, tokens: 2680363 }
id: l-8acec893
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/pairing.rs
  - native/modules/audio_mixers/src/settings.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/audio_mixers/src/service.rs
  - native/modules/audio_mixers/Cargo.toml
  - native/modules/audio_mixers/src/routes.rs
  - native/relay-server/src/captions.rs
  - native/modules/audio_mixers/src/channel.rs
  - native/modules/audio_mixers/src/channel_read.rs
  - native/modules/audio_mixers/src/panel_routes.rs
---

## Decided
The 10-inch panel reads the sends and the channel every few seconds, one TLS request at a time. A change made by the person at the panel now waits for such a reading instead of being refused, because taps on the sends screen were lost whenever one was under way. When the pane turns to another desk, the old desk's stream ends and every answer still on its way is ignored: before that, the faders on show kept controlling the desk chosen before.

## Tried and ruled out
Blaming the bench link for reads that time out after 5 seconds: from the panel's own network, 104 handshakes with the same Relay took at most 0.23 s. The cause on the panel's side was not found. The intercom's requests timed out at the same moment.

## Watch out
A pane that shows one feed of a kind is not rebuilt when only its pick changes, so a view that controls something must compare the pick. A drag stops at -60 dB and never turns a send off. Tested against fake desks only, never a real Avantis.

In the code: firmware/relay-display/main/mixer_client.cpp (s_change, s_read, s_turn), caption_view.cpp (talk_lane).
