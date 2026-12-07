---
title: "Talkback speaker labels use ElevenLabs directly with a key of its own, because Vercel has no live model that tells voices apart"
author: Justin
date: 2026-12-07
branch: talkback-speaker-labels-876
cost: { minutes: 21, tokens: 278213 }
id: l-65f648b1
scope: repo
status: active
replaces: l-3d3ba5c6
src: agent
touches:
  - native/relay-captions/src/transcribe.rs
  - native/relay-captions/src/transcript.rs
  - native/relay-captions/src/session.rs
  - native/relay-captions/src/engine.rs
  - native/relay-server/src/modcaps.rs
  - native/relay-core/src/caps.rs
  - native/modules/talkback/src/service.rs
  - native/relay-config/src/settings.rs
  - native/relay-server/src/settings_routes.rs
  - app/templates/admin.html
---

## Decided
Justin chose on 2026-12-07 (issue 876) to add a direct ElevenLabs key, ending the "one Vercel key only" rule of issue 495 for this one backend. Vercel still did not list Scribe v3 Live.
The server fills in silence itself and renumbers speakers, so the module only ever sees steady ids and merges.

## Tried and ruled out
Waiting for Vercel. Turning the capture's silence gate off for this backend: it would bill every silent second.

## Watch out
Written from ElevenLabs' docs and never run against their live API; the docs disagree with their own schema on some fields.
ElevenLabs closes a socket after 15 s without audio and numbers speakers from zero on each new one. Word times count audio sent, not wall time.
A turn is timed by when it was spoken, so a Talkback line's `from` is widened back (3 s at most, never past the previous line) to meet it.
In the code: native/relay-captions/src/transcript.rs (StreamClock, Voices), session.rs (TAIL_AFTER, KEEPALIVE_AFTER), HEARD_LAG_S in native/modules/talkback/src/service.rs. Page recordings are written compact by RELAY_RECORD_PAGES=1; reformat with indent=1 to keep the diff readable.
