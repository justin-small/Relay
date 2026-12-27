---
title: "An Avantis can report a channel's full settings (EQ, dynamics, sends, patch), so they can be read before a change and put back"
author: Justin
date: 2026-12-27
branch: claude/xenodochial-kepler-13a6e0
cost: { minutes: 11, tokens: 298509 }
id: l-8d0990a6
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/ah.rs
---

## Decided
On 2026-12-27 one muted input of the live Avantis was read in full over AH-Net without changing anything: trim, filters, gate, EQ, compressor, inserts, delay, patch, fader, mute, sends, pre/post, groups, DCAs and meters. This corrects the earlier belief that the desk cannot say its mute, sends or assignments; that is only true of MIDI.
Each processing block is found by asking the desk for its name, then asked for its status. Mixer values come from subscribing with "send the current value".
## Tried and ruled out
MIDI for this: it has no question for any of it.
Writing to prove the decoding: not done, a microphone was live.
## Watch out
The status-read code sits between codes that overwrite and reset the block. Only ever send the read code.
Values were not compared with the console screen. Still raw: compressor ratio, EQ width, pan, preamp model. Inferred: send index to bus name, and that meter group 1 slots 3 and 4 are gate and compressor reduction. Pushes after a change made at the desk were not tested for these values.
In the code: TCP 51321, after ahnet_hello(). Frame F0, four 16-bit words (1, object, our id 3, opcode), 16-bit length, payload, F7; frame by length.
Lookup: object 0, opcode 0x0004, payload name + NUL; the reply's opcode 2 payload is the object. Names count from 01: "Parametric EQ, Input Channel 46", "Compressor, ...", "Gate, ...", "Highpass Filter Input Channel 46", "Digital Attenuator Input Channel 46", "Channel Mapper", "Input Mixer" (0x28).
Read status: opcode 0x000B, reply opcode 2. NEVER 0x000A (set) or 0x000C (reset).
Subscribe: opcode 6, payload 0000, own object, own opcode, wanted opcode, 00 FF.
Input Mixer opcodes, ch from 0: fader 0x2B00+ch, main on 0x2B60+ch, mute 0x2C20+ch (1 = muted); per send m, +ch*56+m: group 0x3040, on 0x4540, pre 0x5A40, level 0x6F40, pan 0x8440; DCA/mute group 0x9940+ch*24+n; UltraFX level 0x2500+ch*16+n.
Channel Mapper 0x1000: 96 records of type + 16-bit index, same types as showfile.rs.
Units: Hz = 4*2^(v/4608); microseconds = 10^((v-1)*0.0001678466796875); dB = signed/256 in status records, (v-0x8000)/256 in mixer values.
EQ record: version, 4 x (gain, freq, width, type, Q type, bypass), bypass. Types: 0 bell, 1 LF shelf, 2 HF shelf, 3 LPF, 4 HPF.
Source: disassembly of Avantis Director V2.03 (its symbols are intact).
