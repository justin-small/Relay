---
title: "The talkback feed is off until the operator turns it on, and speaker labels wait for a backend that reports turns"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 21, tokens: 324888 }
id: l-ecdabae9
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/tests/transcription.rs
  - native/modules/talkback/Cargo.toml
  - native/modules/talkback/src/speakers.rs
  - native/modules/talkback/src/ring.rs
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/feed.rs
  - native/modules/talkback/src/routes.rs
---

## Decided
Issue 95: `/stream?stream=talkback` is owned by the module (`Module::streams`/`stream`), one lane per stream, with `Last-Event-ID` as `<epoch>-<seq>`. No backend reports speakers yet (Scribe v3 Live `diarize` is not in the code), so core's `SessionRequest` gained an optional `on_turn` (`Turn`: speaker, confidence, start/end in epoch seconds) and every line is `speaker: null` until one calls it. A line goes to the speaker with the most overlap; it is not split at a boundary because the seam carries no word times. The viewer port has no sign-in, so the feed answers 403 until the operator sets `"feed": true` (`PUT /api/admin/talkback/feed`), a stand-in until #97's PIN. Speaker ids belong to a session: a start or restart clears the roster, old lines keep their labels.
Justin (2026-12-07, issue 95) chose to ship the talkback stream guarded by an operator switch that is off by default, until #97 puts the PIN on the stream itself.

## Tried and ruled out
Checking the operator's session inside `stream()`: `Module::stream` is sync and `Authorizer::require` is async, so it cannot answer 403 from there. Splitting a line at a turn boundary: no word times in `Transcription`.
Always open on the viewer port: talkback is private and that port has no sign-in. Holding the whole stream until #97: it would leave labelling, rename and merge with no way to read them.

## Watch out
`Ring::amend` restores id, seq and text after any relabel, so rename/merge can never lose or repeat a line. `trail check` flags keyword overlaps with unrelated learnings; none were real conflicts. In the code: native/modules/talkback/src/feed.rs, speakers.rs, service.rs (`on_turn`, `rename_speaker`, `merge_speakers`), native/relay-core/src/caps.rs (`Turn`, `OnTurn`).
#97 should replace the switch, not sit beside it. In the code: native/modules/talkback/src/feed.rs (`stream` answers 403 while `Service::feed_enabled` is false), routes.rs (`PUT /api/admin/talkback/feed`).
