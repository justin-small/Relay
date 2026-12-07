---
title: "Talkback speakers are kept across sessions by a saved roster plus local voice fingerprinting, always operator-confirmed"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 1, tokens: 1107 }
id: l-dc702fe1
scope: repo
status: active
src: agent
touches:
  - app/modules/talkback/static/talkback.js
---

## Decided
Justin chose (2026-12-06, issue 96) to reverse the 2026-11-19 "no saved voices" decision: speakers persist across sessions with both a saved roster of names (shared across lanes) and local voice fingerprinting. Scribe v3 Live gives no fingerprints, so Relay computes its own. Matching only suggests; the operator confirms. Prints are stored only for named people, with Forget, forget-all and a settings off switch.

## Tried and ruled out
Roster only with no voice data, and roster plus auto-suggest from input and speaking order: offered, not chosen (Justin picked roster plus fingerprinting).

## Watch out
Voice prints are biometric data and the audio-reading code takes untrusted bytes, so it needs a fuzz target. The local model and its licence are not chosen yet, and the false-match rate between different people must be measured before shipping.

In the code: native/modules/talkback (relay-module-talkback) and app/modules/talkback/static/talkback.js; no code changed yet, only the issue body.
