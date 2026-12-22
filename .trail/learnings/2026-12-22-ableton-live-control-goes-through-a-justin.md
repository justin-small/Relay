---
title: "Ableton Live control goes through a script inside Live, installed in the User Library, and marker changes have to wait a tick"
author: Justin
date: 2026-12-22
branch: main
cost: { minutes: 50, tokens: 994826 }
id: l-bcd4f049
scope: repo
status: active
src: agent
touches:
  - docs/ableton-spike.md
  - tools/ableton-spike/RelaySpike/__init__.py
  - native/relay-helper/src/ableton.rs
  - native/relay-helper/src/lib.rs
  - native/relay-helper/src/config.rs
  - native/relay-helper/src/client.rs
  - native/relay-helper/src/main.rs
  - native/relay-helper/tests/ableton.rs
  - native/relay-helper/tests/end_to_end.rs
  - native/modules/ableton/Cargo.toml
---

## Decided
Live has no network API, so Relay controls it with a small Python script loaded inside Live, reached only from the Relay Helper on the same computer. Proved on Live 12.4.16 on macOS.
The admin page holds core's and every module's page at once. The Ableton page prefixes its ids "abl" because "ab" is already the audio bus's.

## Tried and ruled out
- Putting the script in Live's preferences "User Remote Scripts" folder: Live never lists it (that folder is only for Instant Mappings text files).
- Moving the playhead and adding a marker in the same step: the move lands a tick later, so each marker appeared at the previous position named "1", "2", "3".
- Reading a property a track type lacks (master mute, MIDI track meters) with a plain getattr default: Live raises RuntimeError, not AttributeError.
Short "ab" ids: the status block silently drew into the audio bus's element. No console error, contract tests and page renders all passed; only a browser screenshot showed the block missing.

## Watch out
Live builds its control-surface list and loads script code at launch, so a new or changed script needs a restart. Windows is untested.

In the code: tools/ableton-spike/RelaySpike/__init__.py; ~/Music/Ableton/User Library/Remote Scripts; docs/ableton-spike.md.
A new module page should be looked at in a real browser, not only rendered by the tests.

In the code: app/modules/ableton/static/ableton.js; app/static/audiobus.js (drawState).
