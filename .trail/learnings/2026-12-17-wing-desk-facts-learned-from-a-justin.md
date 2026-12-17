---
title: "WING desk facts learned from a live read-only probe: reply shapes, no OSC meters, scene list not served by /$ctl/lib"
author: Justin
date: 2026-12-17
branch: main
cost: { minutes: 2, tokens: 116445 }
id: l-58a288a1
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/behringer.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/src/models.rs
---

## Decided
Probed a real WING Compact (fw 3.1.2) on 2026-12-17 with read-only OSC queries only. Findings the code cannot tell:
- Discovery: UDP broadcast "WING?" to port 2222 returns `WING,<ip>,<name>,<model>,<serial>,<fw>`.
- Replies are `,sff` (text, normalised, real dB) for faders and sends, `,sfi` for mute and colour, `,s` for names; wing_number taking the last number is right. `-oo` text has real value -144.
- Counts match the model: 40 channels (41 gets no reply), 16 buses, 4 mains, 16 DCAs.

## Tried and ruled out
- Meters over OSC: no meter node answers (`$vu`, `$meter`, `$mtr`), so the WING cannot be metered through the OSC driver; it needs the native protocol on 2222.

## Watch out
- `/$ctl/lib` answers with child node names, not scene names, so `wing_scenes` probably never fills the scene list; `$scenes` was empty and `$actidx` read 0.
- WING_COLOURS[8] maps to "pink" but the desk reported channel "Media" as colour 8; the real WING list is likely 1 gray-blue ... 8 orange ... 12 mauve. Unconfirmed against the desk's screen.
In the code: native/modules/audio_mixers/src/behringer.rs (WING_COLOURS, wing_scenes), drivers.rs (Wing::osc_queries), models.rs (wing, meters: false).
