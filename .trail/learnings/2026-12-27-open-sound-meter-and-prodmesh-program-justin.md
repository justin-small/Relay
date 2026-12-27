---
title: "Open Sound Meter and ProdMesh program mode send digital full-scale levels, so Relay must not treat every number as room sound"
author: Justin
date: 2026-12-27
branch: test/sound-meters-1243
cost: { minutes: 38, tokens: 520024 }
id: l-bd13c567
scope: repo
status: active
src: agent
touches:
  - native/modules/open_sound_meter/src/packet.rs
  - native/modules/open_sound_meter/src/service.rs
  - native/modules/prodmesh_rta/src/message.rs
  - app/modules/prodmesh_rta/templates/prodmesh_rta.html
  - app/modules/open_sound_meter/templates/open_sound_meter.html
  - native/modules/open_sound_meter/tests/properties.rs
  - native/modules/open_sound_meter/tests/open_sound_meter.rs
  - native/modules/prodmesh_rta/tests/prodmesh_rta.rs
  - docs/guide/src/66-signal-checks.md
  - native/modules/open_sound_meter/src/settings.rs
---

## Decided
- Open Sound Meter sends levels relative to digital full scale and adds 140 only when it draws them, so Relay adds the same 140. Digital silence is clamped to a very low reading, never dropped, so a silent input still counts as receiving.
- ProdMesh in program mode measures a mix, not a room. Relay takes its loudness and signal state but publishes no level or spectrum from it.
- Open Sound Meter's greetings and ProdMesh's silence start/end events are known messages without a level. They must not count as unreadable.

## Tried and ruled out
- Judging from made-up packets: the old tests passed while Relay could read nothing the real Open Sound Meter sends.
- Raising the five second limit: both programs send about every tenth of a second, silent or not.

## Watch out
- Open Sound Meter keeps greeting once a second after its measurement stops, so packets arriving does not mean levels arriving.
- Its Server switch is off again after every restart.
- Two measurements in one Open Sound Meter both send levels, and Relay shows whichever came last.

In the code: `native/modules/open_sound_meter/src/packet.rs` (`read_packet`, `SPL_OFFSET`), `native/modules/prodmesh_rta/src/message.rs`; recordings in each module's `tests/fixtures/`. Open Sound Meter 1.5.2 multicasts to 239.255.42.42:49007; ProdMesh Remote RTA 0.8.0 serves `ws://<host>:8517/api/stream`.
