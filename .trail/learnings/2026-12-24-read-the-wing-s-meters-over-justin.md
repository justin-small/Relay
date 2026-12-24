---
title: "Read the WING's meters over its native protocol, and name the report again before it expires"
author: Justin
date: 2026-12-24
branch: main
cost: { minutes: 18, tokens: 419792 }
id: l-336e2225
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/wing_meters.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/audio_mixers/src/models.rs
  - native/modules/audio_mixers/src/mirror.rs
  - native/modules/audio_mixers/src/behringer.rs
  - native/modules/audio_mixers/src/bench.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/modules/audio_mixers/tests/common/rig.rs
  - native/modules/audio_mixers/tests/desks.rs
---

## Decided
WING control stays on OSC; only the levels use the native protocol, because the desk does not offer meters over OSC. A meter failure never marks the desk lost. Channels show their input level and buses their output level.
The byte layout was checked against three sources: libwing, Bitfocus Companion's WING module and the wing-mcp-server docs. It has not been tried on a real WING.

In the code: native/modules/audio_mixers/src/wing_meters.rs, and wing_meters_loop in src/drivers.rs. TCP 2222 asks, UDP carries the levels: a 4-byte report id, then 8 big-endian i16 words per strip in 1/256 dB.

## Tried and ruled out
Copying libwing's request writer as it is: it leaves a 0xDF byte in data unescaped, and it treats the 4-byte report id as an id plus a port.
Only sending a renewal after a gap: a report ends 5 seconds after it was last named, and a late renewal does not bring it back. The whole subscription has to be sent again.

## Watch out
A fuzz target fed only raw bytes rarely reaches a whole packet, since a packet must be the full length for its strips. Coverage stayed at 32 until the target also repeated its data to fill a packet; then it reached 62.
Companion's WING module includes a WING emulator with a meter server, useful for a second check without the desk.
