---
title: "WING desk facts from a live probe: colours count from 1 (7 yellow, 9 red), no OSC meters, scene list not served by /$ctl/lib"
author: Justin
date: 2026-12-17
branch: main
cost: { minutes: 7, tokens: 16600 }
id: l-fa072aa1
scope: repo
status: active
replaces: l-58a288a1
src: agent
touches:
  - native/modules/audio_mixers/src/behringer.rs
  - native/modules/audio_mixers/src/drivers.rs
  - native/modules/audio_mixers/tests/codecs.rs
---

## Decided
Probed a real WING Compact (fw 3.1.2) on 2026-12-17; wrote only to a spare channel.
- Discovery: UDP broadcast "WING?" to port 2222 returns `WING,<ip>,<name>,<model>,<serial>,<fw>`.
- Replies are `,sff` (text, normalised, real dB) for faders and sends, `,sfi` for mute and colour, `,s` for names.
- Colour: write counts from 1 (7 is yellow, 9 is red, confirmed on screen); the answer's text is that same number but its last argument counts from 0. Read the text, not the last number.
- Counts: 40 channels, 16 buses, 4 mains, 16 DCAs. Names cap at 16 characters.

## Tried and ruled out
- Meters over OSC: no meter node answers (`$vu`, `$meter`, `$mtr`); WING meters need the native protocol on 2222.

## Watch out
- `/$ctl/lib` answers with child node names, not scene names, so `wing_scenes` probably never fills the scene list.
- Only colours 7 and 9 are proved; the screen shows 18 swatches and the table covers 12. "Link customization to source" shows the source's colour, hiding the channel's own.
In the code: native/modules/audio_mixers/src/behringer.rs (WING_COLOURS, wing_colour_number), drivers.rs (Wing::osc_apply), models.rs (wing, meters: false).
