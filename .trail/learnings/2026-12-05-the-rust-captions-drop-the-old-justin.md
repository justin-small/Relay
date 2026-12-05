---
title: The Rust captions drop the old PortAudio and lane capture sources instead of porting them
author: Justin
date: 2026-12-05
branch: main
cost: { minutes: 4, tokens: 128033 }
id: l-25d155ea
scope: repo
status: active
src: agent
touches:
  - native/modules/intercom/src/supervisor.rs
  - native/modules/intercom/tests/supervisor.rs
  - docs/rust-server.md
  - app/audiobus.py
  - app/audio.py
  - native/modules/intercom/src/download.rs
  - ".github/workflows/tests.yml"
---

## Decided
Issue 778, 2026-12-05: nothing to port. The app's own captions already read only an audio bus lane, which is what the Rust tap does; the sound-device source opens nothing and only names a device. The LiveKit download and the Windows job object had already landed with the intercom port, so they only needed a Windows test.
## Tried and ruled out
Porting a PortAudio capture source: it would copy code the app no longer runs.
## Watch out
The Rust rule that turns an old install's saved audio input into a bus lane has no caller yet. The cutover (665) must call it before the app's config loading goes, or an old install loses its input.
In the code: relay_audio::normalize::migrate_legacy_input, app/audiobus.py migrate_legacy_input, docs/rust-server.md "Live captions (#659)".
