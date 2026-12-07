---
title: "Talkback keyword alerts wait a moment on the last word, and never fire the same words twice"
author: Justin
date: 2026-12-07
branch: talkback-keyword-alerts-839
cost: { minutes: 2, tokens: 14728 }
id: l-43f16a87
scope: repo
status: active
replaces: l-c074ef5c
src: agent
touches:
  - native/modules/talkback/src/alerts.rs
  - native/relay-captions/src/transcript.rs
---

## Decided
Issue 839. A match that ends the partial text is held until something follows it or 600 ms pass, because a backend can send one word in two pieces. What fired is counted per line so the finished line does not fire it again.

## Tried and ruled out
Firing a trailing match at once: "go" fires on the start of "going". Waiting for the finished line: it can be 10 s late. Mutation testing with --in-place: a run that is stopped leaves a mutated line in the source.

## Watch out
The engine can commit a line short of its last words and send them in the next one; those are carried over so they do not fire twice. For mutation testing, link the rest of the repository beside the temporary copy (see the learning on that) instead of editing in place. After any stopped in-place run, search the source for "cargo-mutants".

In the code: native/modules/talkback/src/alerts.rs (Tracker, SETTLE), native/relay-captions/src/transcript.rs (commit_idle).
