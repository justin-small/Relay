---
title: A sound desk is only called lost when it stops answering something it has already answered
author: Justin
date: 2026-12-22
branch: fix/1051-desk-reconnect
cost: { minutes: 10, tokens: 234156 }
id: l-f0d2397b
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/net.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/mirror.rs
  - native/modules/audio_mixers/src/service.rs
  - native/modules/audio_mixers/src/board.rs
  - native/modules/audio_mixers/src/panel.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/audio_mixers/src/routes.rs
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/modules/audio_mixers/tests/common/rig.rs
---

## Decided
Issue 1051. Desks with something to ask are asked it every few seconds and dropped after a silence. Allen & Heath MIDI desks re-ask the name of the last channel that answered on this connection; with none answered there is no quiet limit, only TCP keepalive. UDP desks get one query with every keepalive, and are read again in full when the link comes up or after a gap.

## Tried and ruled out
Timing the quiet against the 30 s name poll: a healthy desk is quiet longer than the lost limit between polls. Asking a fixed channel: a show without it would look like a dead desk for ever.

## Watch out
Not tried on real hardware. In code, the WING was only subscribed to, never probed, so a WING switched on after Relay was never asked anything once the full ask was lost.

In the code: native/modules/audio_mixers/src/drivers.rs (tick, udp_session, packet).
