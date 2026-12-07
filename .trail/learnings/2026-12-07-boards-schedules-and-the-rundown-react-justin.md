---
title: "Boards, schedules and the rundown react to keyword alerts through a neutral cue, and a cue can only start captions early, never on its own"
author: Justin
date: 2026-12-07
branch: talkback-881-884
cost: { minutes: 26, tokens: 448663 }
id: l-18b39c8f
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/feed.rs
  - native/modules/talkback/src/service.rs
  - app/modules/talkback/static/viewer.js
  - app/modules/crew/static/chat.js
  - native/relay-core/src/caps.rs
  - native/modules/talkback/src/cues.rs
  - native/modules/talkback/src/lib.rs
  - native/relay-server/src/scheduler.rs
  - native/relay-server/src/settings_routes.rs
  - native/relay-server/src/schedules_routes.rs
---

## Decided
Issue 883, Justin chose all three consumers. A shared alert is offered as a "cue" in relay-core, so core never names Talkback; cues carry the alert name, place and time, never the words, because boards can be public. The scheduler starts early only within an hour of a picked window, and that window stops it.
Issue 884 stays open: the 0.6 voice threshold is unchanged until real comms audio is scored.
## Tried and ruled out
A cue starting captions at any time: a misheard word would leave a billed session with no end. The alert's own run action already covers an unscheduled start.
## Watch out
The voice numbers on the repo's clips are clean audio, not comms.
In the code: native/relay-core/src/caps.rs (CUE_HEARD, Cues), native/relay-server/src/scheduler.rs (EARLY_S, heard), native/modules/talkback/examples/voice_accuracy.rs
