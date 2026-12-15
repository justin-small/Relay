---
title: "A module's fault on the signal path replaces core's plain ok for the same hop, and Dante owns its subscription hops"
author: Justin
date: 2026-12-15
branch: signal-path-hops-931
cost: { minutes: 14, tokens: 412221 }
id: l-e10060d7
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/trace.rs
  - app/static/signal_trace.js
  - native/relay-server/src/network_routes.rs
  - native/modules/signalmap/src/patch.rs
  - native/modules/signalmap/src/routes.rs
  - native/modules/dante/src/trace.rs
  - native/modules/audio_mixers/src/trace.rs
  - native/modules/wireless_mics/src/trace.rs
  - native/modules/ndi/src/trace.rs
  - native/modules/obs/src/trace.rs
---

## Decided
Issue 931. A hop that is muted, offline or broken wins over an "ok" route between the same two points, so a route the gear reports never hides a mute. Dante's subscription hops moved from the Signal map into the Dante module, so switching one off does not take the other's knowledge with it. Devices whose outputs or inputs no gear reports (wireless receivers, OBS capture inputs) offer connectors, so the operator records the cable instead of Relay guessing it.
## Tried and ruled out
Drawing every desk send that is off: it floods the path. Off sends are drawn only for a mix nothing is sent to.
## Watch out
A desk's main bus is not mirrored, so the path stops at mixes. Not tried on real gear.
The live sound desk test fails on a computer running Avantis Director, which listens on the port the test expects to be closed.
In the code: native/relay-show/src/trace.rs (FAULTS), native/modules/*/src/trace.rs, tests/test_audio_mixers_live.py.
