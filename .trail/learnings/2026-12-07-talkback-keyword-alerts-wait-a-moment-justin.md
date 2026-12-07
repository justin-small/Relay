---
title: "Talkback keyword alerts wait a moment on the last word, and never fire the same words twice"
author: Justin
date: 2026-12-07
branch: talkback-keyword-alerts-839
cost: { minutes: 16, tokens: 313078 }
id: l-c074ef5c
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/alerts.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - app/modules/talkback/static/talkback.js
  - app/modules/talkback/templates/talkback.html
  - app/modules/talkback/static/viewer.js
  - native/modules/talkback/tests/talkback.rs
  - docs/rust-server.md
---

## Decided
Issue 839. A match that ends the partial text is held until something follows it or 600 ms pass, because a backend can send one word in two pieces. What fired is counted per line so the finished line does not fire it again.

## Tried and ruled out
Firing a trailing match at once: "go" fires on the start of "going". Waiting for the finished line: it can be 10 s late.

## Watch out
The engine can commit a line short of its last words and send them in the next one; those are carried over so they do not fire twice. Mutation testing this crate needs --in-place (so no -j2): the default copy of native/ lacks the app/ templates the crate includes, and nothing compiles.

In the code: native/modules/talkback/src/alerts.rs (Tracker, SETTLE), native/relay-captions/src/transcript.rs (commit_idle).
