---
title: "Talkback words cannot be stress-tested through the running server, because rehearsal opens no session and the transcription addresses are fixed"
author: Justin
date: 2026-12-08
branch: intercom-fixes-862-874
cost: { minutes: 3, tokens: 163763 }
id: l-406f1c35
scope: repo
status: active
src: agent
touches:
  - tools/stress.py
  - docs/stress-testing.md
  - native/relay-captions/src/transcribe.rs
  - native/modules/talkback/tests/talkback.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/viewer.rs
  - native/modules/talkback/src/feed.rs
---

## Decided
Stress talkback in two parts: connections and routes through the running server, and the words (ring, keyword alerts, feed fan-out) in process with the module tests' fake transcription backend.

## Tried and ruled out
Pointing a real server at a fake transcription service: the websocket addresses are constants with no override, and rehearsal mode refuses to start a talkback lane.

## Watch out
desktop-3f (WSL Ubuntu-24.04) has no NDI runtime, so the loaded stress state cannot run there; the Windows side has no cargo or Python.

In the code: tools/stress.py (scenario talkback), native/relay-captions/src/transcribe.rs (OPENAI_WS, GATEWAY_WS, ELEVENLABS_WS), native/modules/talkback/tests/talkback.rs (FakeSession).
