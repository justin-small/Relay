# What Relay can read and set on each sound desk

For Audio Mixers (`native/modules/audio_mixers`) and the paired panel (#1276, #1277). "Gap" means that Relay has no safe, known
way to do it, so nothing in Relay offers it.

**No model has been proved on a real desk as a whole** (`TESTED` in `src/models.rs` is empty). On one Avantis (firmware 2.03), faders,
mutes, names and colours were set and read back. Everything else is built from the published protocols and checked against the
fakes. Firmware versions are known only for that Avantis.

## By desk

| | Avantis | dLive | GLD | Qu | SQ | X32 / M32 | WING | Yamaha |
|---|---|---|---|---|---|---|---|---|
| Faders and mutes | yes | yes | yes | yes | yes | yes | yes | yes |
| Names and colours | yes, 8 letters | yes, 8 | yes, 8 | yes, 6 | gap | yes, 12 | yes, 16 | yes, 8 (DM3, DM7: 32) |
| Scene recall | 500 | 500 | 500 | 100 | 300 | 100 | 999 | 100 to 500 |
| Send level and on/off, set | yes | yes | yes | gap | yes | yes | yes | yes |
| Send level and on/off, read | AH-Net | gap | gap | gap | yes | yes | yes | yes |
| Send pre or post, read | AH-Net | gap | gap | gap | gap | gap | gap | gap |
| Pan, send pre or post, groups of an input, set | AH-Net (3) | gap | gap | gap | gap | gap | gap | gap |
| Assign to main, DCA, mute group | yes | gap | gap | gap | gap | gap | gap | gap |
| Preamp gain, pad, 48V | yes (1) | gap | gap | gap | gap | gap | gap | gap |
| Input processing, read | AH-Net | gap | gap | gap | gap | gap | gap | gap |
| Meters | inputs, AH-Net (2) | gap | gap | gap | gap | dBFS | dBFS | gap |

AH-Net is Director's own protocol, switched on for each desk.

1. The desk's own 12 sockets and the first 64 of a GX4816 (SLink), as the input is patched at that moment. Setting one is not proved
   on a real desk.
2. Before the fader. The zero point is not confirmed, so the panel never claims a clip.
3. Tried on Director V2.03 offline only, never on a real desk. Each value is read back after it is written. With stereo groups in the show the
   order of the buses is not known, so groups and pre or post are refused.

Sends go on the panel's faders only where they can be read, and only to mixes. On an Avantis, FX and matrix sends cannot be read
back, and with stereo groups in the show the order of the buses is not known, so Relay says so instead of guessing.

## Asked for in #1277

| Feature | On the panel | Why not, or what is missing |
|---|---|---|
| Input meters, peak | yes | Avantis, X32, M32, WING |
| Clip | X32, M32, WING | The Avantis's zero point is not confirmed |
| Output meters | gap on Avantis | The groups are in the stream; which number is which output is only inferred ([avantis-meters.md](avantis-meters.md)) |
| RTA | gap | No known message carries it |
| Three banks, edited on the panel | yes | |
| Channel names and colours | yes | |
| Input processing, EQ curve, bypass states | yes, view only | Avantis with AH-Net. The curve is worked out from the settings with the usual filter shapes |
| Mix processing | gap | Only the input records have been decoded |
| Gain reduction | gap | Not found in the meter stream |
| Mix, matrix, FX, main and DCA masters | yes | |
| DCA, mute group and main assignment | yes | Avantis |
| Groups and FX assignment | view only | |
| Sends on faders, level and on/off | yes | See above |
| Send pre or post | yes | Avantis with AH-Net (3). On the sends faders, for the selected input |
| Pan | yes | Avantis with AH-Net (3) |
| PAFL and the monitor path | gap | No published message |
| Gain, pad, 48V | yes | Avantis. 48V asks first |
| Trim, polarity, filters, gate, EQ, compressor, delay | view only | Setting them needs AH-Net's write message, which Relay must never send: it has no published meaning and was never tried |
| GEQ, NEQ, ducker | gap | Not decoded |
| Scene recall | yes | Asks first |
| Library recall, FX parameters, tap tempo | gap | No published message |
| SoftKeys | gap | No published message triggers them or gives their names |
| Signal generator | gap | No published message |

## How a panel's changes are kept safe

- Pairing: the panel makes a key and shows a code made from that key and Relay's certificate. An operator who may manage Audio Mixers
  compares it and chooses the access (`src/pairing.rs`). The panel keeps the certificate and sends its key to no other.
- Each request is checked against the pairing, the desk and the access (`src/panel_routes.rs`). The public wall stays read-only.
- Each change carries what the panel was showing. What the desk does not report by itself (an Avantis's sends, assignments and
  preamps) is read from it just before.
- Panels never retry a change, and ask for none until someone holds **Hold to mix**.

To check all this without a desk, use `relay-mock` ([mock-server.md](mock-server.md)). Never run tests against a desk in use.

## What AH-Net could still give (found 2027-01-02, not built)

"Avantis Director" V2.03 keeps its symbols, and offline it answers AH-Net on 51321 like a desk. So most of what the tables above call a gap has
no *published* message but does have one Director itself uses. None of these is in Relay yet.

| Item of #1289 | What was found | Still needed |
|---|---|---|
| Mixer values (pan, sends, pre, groups, DCAs, FX sends) | The mixer takes a value under the number it reports it with. Level: `0x8000 + dB*256`; switch: one byte. FX send levels (`0x2500 + input*16 + n`) set and read back | Relay writes pan, pre and groups. FX sends: a panel control |
| Processing (trim, filters, gate, EQ, compressor, delay), also of mixes | Director has objects named for mix channels too, and handles a message per parameter (opcodes from `0x1000`) as well as the whole record (`0x000A`) | Map each parameter's opcode. Do not write whole records: they would undo a change made at the desk meanwhile |
| GEQ, ducker, FX parameters, tap tempo, signal generator, RTA | Objects and handlers exist (`Graphic EQ, …`, `FX Global Tap Tempo`, `Signal Generator Manager`, `RTA Control Manager`) | Map and try each |
| Output meters, clip, gain reduction | Director has meter objects for each | Levels cannot be checked offline: needs audio through an isolated desk |
| PAFL, libraries, SoftKeys | Director has the classes | Not examined |
| Preamp gain, pad, 48V | | Proof on a real desk |
