---
title: "A full alert stream refuses the new page instead of closing the oldest, and offline speech processes share a thread budget"
author: Justin
date: 2026-12-26
branch: worktree-agent-a0c581388c8198fa5
cost: { minutes: 19, tokens: 76111 }
id: l-06945914
scope: repo
status: active
src: agent
touches:
  - native/relay-show/src/alerts/mod.rs
  - native/relay-captions/src/offline/load.rs
---

## Decided
Issues 1215 and 1216. Both alert streams (buttons and stage messages) have the same higher limit and answer a page past it with "too many", because every open alert page reads both. The offline transcribers and diarizers together get about half the computer's logical threads: the first one started keeps what it always had, later ones share what is left, and nothing is taken from one that runs.

## Tried and ruled out
Raising the limit for one stream only: the other would still close the oldest page. Closing the oldest at the limit: the closed page reconnects at once without backing off and pushes out the next, for ever. Sharing one engine process between feeds: it reads one request at a time, so one room would wait on another.

## Watch out
The engine's compute threads spin while waiting, so asking for more than the physical cores slows every process. The saving on real hardware was not measured. An engine can only be told its threads as it starts, so a first feed keeps its full share after others join.
In the code: `native/relay-show/src/alerts/mod.rs` (`MAX_PAGE_STREAMS`, `Readers`) and `native/relay-captions/src/offline/load.rs` (`Threads`, `Pace`).
