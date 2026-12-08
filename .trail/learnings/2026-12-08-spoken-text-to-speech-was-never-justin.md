---
title: "Spoken text-to-speech was never built, even though its issue is closed and a later issue relies on it"
author: Justin
date: 2026-12-08
branch: main
cost: { minutes: 1, tokens: 4375 }
id: l-e45ca5bb
scope: repo
status: active
src: agent
touches:
  - native/relay-audio/src/bus.rs
  - native/relay-captions/src/aimodels.rs
  - native/relay-ndi/crates/relay-ndi/src/picture.rs
  - ios/RelayCrew/README.md
---

## Decided
Nothing was decided. Found in a review of open issues on 2026-12-08: issue 256 (spoken translation) was closed as not planned, but issue 809 says its being closed means the speech path exists. Check an issue's close reason before treating it as built.

## Watch out
- The audio bus lists "Spoken translation" destinations and the AI models page lists a task for it, so the code looks as if speech works. No speech synthesis was found under native/.
- Issues 143 and 151 also say to build after issue 142 (song mode), closed as not planned.

In the code: native/relay-audio/src/bus.rs (destinations), native/relay-captions/src/aimodels.rs (TASKS). Check with `gh issue view 256 --json stateReason`.
