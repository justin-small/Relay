---
title: "Offline captions run a separate engine program behind the same connection the online services use, in core rather than as a module"
author: Justin
date: 2026-12-14
branch: offline-captions
cost: { minutes: 21, tokens: 406316 }
id: l-92494ab1
scope: repo
status: active
src: agent
touches:
  - native/relay-captions/src/session.rs
  - native/relay-captions/src/transcribe.rs
  - native/relay-captions/src/engine.rs
  - native/relay-config/src/settings.rs
  - native/relay-server/src/captions.rs
  - native/relay-server/src/settings_routes.rs
  - native/relay-server/src/app.rs
  - native/relay-config/src/lib.rs
  - app/static/aimodels.js
  - docs/guide/src/33-admin-panel.md
---

## Decided
The local transcriber is a pinned parakeet.cpp server on loopback, offered as one more backend behind the connection seam, so sessions, lines and Talkback need no second path. It is core because transcription backends are core and failover has to live in the engine. The models read whole clips, so the room's audio is cut at pauses and the open line is re-read now and then. A refused key is not treated as an outage: the operator has to see and fix it.
In the code: native/relay-captions/src/offline/, Connect::offline_ready, Captions::watch_cloud.
A mid-size model has to be timed on the Windows build before Relay offers it there. On a Xeon W-2135, an 8.5 s clip took about 56 s with Redux on 4 threads (37 s on 8), on every read, against about 2 s on Linux on the same machine. TDT-CTC 110M took 0.35 s and Parakeet Ultra q8 1.3 s there.
In the code: native/relay-captions/src/offline/install.rs (MODELS), pinned parakeet.cpp v0.6.1 win-cpu-x64.

## Tried and ruled out
Making it a module: a module cannot take over the captions' own session when the service is lost.
More threads: helps a little, nowhere near enough. Other packed models are not affected (Phonon 2.5 packed was fast), so it is not all packed weights.

## Watch out
Anything that opens transcription sessions must use the Offline connector, not a bare WebSocket one, or offline addresses fail. A connection that silently stops carrying data is only noticed once the socket errors.
A speed measured on Linux says nothing about the Windows build. macOS and Linux arm64 are untimed. The hand-run real-engine test is in native/relay-captions/tests/offline.rs.
