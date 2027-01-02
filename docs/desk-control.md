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
| Assign to main, DCA, mute group | yes | gap | gap | gap | gap | gap | gap | gap |
| Preamp gain, pad, 48V | yes (1) | gap | gap | gap | gap | gap | gap | gap |
| Input processing, read | AH-Net | gap | gap | gap | gap | gap | gap | gap |
| Meters | inputs, AH-Net (2) | gap | gap | gap | gap | dBFS | dBFS | gap |

AH-Net is Director's own protocol, switched on for each desk. Relay only reads with it.

1. The desk's own 12 sockets and the first 64 of a GX4816 (SLink), as the input is patched at that moment. Setting one is not proved
   on a real desk.
2. Before the fader. The zero point is not confirmed, so the panel never claims a clip.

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
| Send pre or post | view only | Avantis. No published message sets it |
| Pan | view only | Avantis. No published message sets it |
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
