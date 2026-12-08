---
title: "Talkback words cannot be stress-tested through the running server, and the stress run must lift every rate limit class"
author: Justin
date: 2026-12-08
branch: intercom-fixes-862-874
cost: { minutes: 17, tokens: 51463 }
id: l-4b5c1c8c
scope: repo
status: active
replaces: l-406f1c35
src: agent
touches:
  - app/modules/intercom/migrations/0006_browser_session.sql
  - app/modules/intercom/static/crew.css
  - app/modules/intercom/static/crew.js
  - app/modules/intercom/templates/crew.html
  - app/modules/intercom_remote/static/phone.html
  - app/modules/intercom_remote/static/phone.js
  - native/modules/intercom/src/devices.rs
  - native/modules/intercom/src/lib.rs
  - native/modules/intercom/src/presence.rs
  - native/modules/intercom/src/routes.rs
---

## Decided
Stress talkback in two parts: connections and routes through the running server, and the words (ring, keyword alerts, feed fan-out) in process with the module tests' fake transcription backend.
The stress tool lifts every rate limit class, including the static and operator ones added for the panel lockout. A new class must be added to it too.

## Tried and ruled out
Pointing a real server at a fake transcription service: the websocket addresses are constants with no override, and rehearsal mode refuses to start a talkback lane.
Reading thousands of errors on a static script as a server fault: it was the 12,000 a minute page-file limit.

## Watch out
On desktop-3f (WSL) the NDI SDK is unpacked in /root/ndi-sdk-dl, not installed system-wide: set NDI_RUNTIME_DIR_V6 to its lib/x86_64-linux-gnu folder, and avahi-daemon must be running. Builds need CC=clang-21 CXX=clang++-21.
With six synthetic cameras, STRESS-720-1 reports 0 fps (cause not yet found).

In the code: tools/stress.py (Server config, scenario talkback), native/relay-server/src/harden/limits.rs, native/relay-captions/src/transcribe.rs, native/modules/talkback/tests/talkback.rs (FakeSession).
