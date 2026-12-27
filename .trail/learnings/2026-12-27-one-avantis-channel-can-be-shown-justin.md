---
title: "One Avantis channel can be shown read-only in Relay, and the values were checked against the console's own screens"
author: Justin
date: 2026-12-27
branch: claude/xenodochial-kepler-13a6e0
cost: { minutes: 1, tokens: 9301 }
id: l-ad451007
scope: repo
status: active
replaces: l-8d0990a6
src: agent
---

## Decided
Justin asked (2026-12-27) for read-only screens of one Avantis channel, laid out like the console's own Processing screens. Relay reads them over AH-Net on their own short connection, only while someone has the Channel tab open, and sends nothing but look-ups, reads and follows. A test fails if any other code is ever sent.
The decoding was compared with nine photos of the console's screens for one muted input, and the same reads gave sensible values on all 96 inputs. This replaces the earlier note, which had not been checked against the console. It also corrects the belief that the desk cannot say its mute, sends or assignments: that is only true of MIDI.
Values that could not be worked out are shown as "Not known" and never guessed.
## Tried and ruled out
MIDI for this: it has no question for any of it.
Writing to prove a value: not done, the desk was live. Justin also asked that tests never run against the real console: use the fake desk.
Showing the compressor's controls for every type: only the two Manual types' record was decoded, so the others show type, state and side chain only.
## Watch out
The read code sits between codes that overwrite and reset the block. Only ever send 0x0004, 0x0006 and 0x000B; never 0x000A (set), 0x000C (reset) or 0x000E.
The finished screens have only been run against a fake desk; the decoding was checked against real records.
Still inferred, not confirmed: which send number is which bus (groups, then mono aux, then stereo aux), delay time as samples at 96 kHz, the insert's "in use" byte, and the pan range. What is inserted, stereo width and processing order are not read.
The console cuts off decimals where Relay rounds, so a value can differ by 0.1.
In the code: TCP 51321, after ahnet_hello(). Frame F0, five 16-bit words (1, object, own id, opcode, length), payload, F7. The answer puts the own id first and the object second, so different own ids let many asks go out at once. Frame by length: a value can hold F7.
Lookup: object 0, opcode 0x0004, name + NUL; opcode 2 is found, 3 is not. Names count from 01, for example "Parametric EQ, Input Channel 02".
Follow: opcode 6, payload 0000, own object, own opcode, wanted opcode, 00 FF (00 00 for meters).
Units: Hz = 4*2^(v/4608); microseconds = 10^((v-1)*0.0001678466796875); dB = signed/256 in records, (v-0x8000)/256 in mixer values. The record layouts are in channel.rs with the bytes they were checked against in tests/channel.rs.
Source: Avantis Director V2.03's own symbols, then the real desk.
