---
title: "Audio Mixers is offered by name to core, because the Rust core has no consumer for gear adoption, board presses or the status feed yet"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 25, tokens: 869629 }
id: l-46423f15
scope: repo
status: active
src: agent
---

## Decided
Issue 676: the five desk families are one crate; what the Rust core cannot consume yet (gear adoption, board press, status feed, pills, Network-page rename) is provided as named capabilities and documented, not faked. The mic-name picker needed `Host::people()`, added through `Authorizer::people` (default None), so core has no knowledge of the module.

## Tried and ruled out
`try_send_to` for the UDP startup queries: an X32 got only part of the burst and lost names. A bigger receive buffer, an awaited `send_to` for the queries and a WouldBlock fallback in `osc()` fixed it.
A quickcheck level round trip over -60..10 dB: at or below -54 dB the A&H fader is 0 (off) as in Python, so the property covers -53..10.

## Watch out
In the code: `native/modules/audio_mixers/src/drivers.rs` (UDP session, `Driver::osc`), `relay-core/src/caps.rs` (`GearRename`, `PatchList`), `relay-core/src/access.rs` (`people`).
