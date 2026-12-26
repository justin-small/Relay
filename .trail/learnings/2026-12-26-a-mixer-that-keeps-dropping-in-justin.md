---
title: "A mixer that keeps dropping in the test setup was a fake that never answered, and Linux servers use jemalloc because glibc keeps burst memory"
author: Justin
date: 2026-12-26
branch: work/issues-1211-1214
cost: { minutes: 62, tokens: 259690 }
id: l-8f606667
scope: repo
status: active
src: agent
touches:
  - native/modules/audio_mixers/src/drivers.rs
  - native/relay-show/src/netmap.rs
  - docs/ui-audit/verification.md
  - native/modules/audio_mixers/tests/desks.rs
  - native/relay-server/src/main.rs
  - native/modules/audio_mixers/tests/common/fakes.rs
  - native/relay-server/Cargo.toml
  - native/relay-server/src/lib.rs
  - native/Cargo.lock
  - docs/rust-server.md
---

## Decided
Issue 1211 item 6: the sound desk that dropped for a few seconds was the made-up Yamaha. It ignored the question Relay asks a quiet desk, so Relay called it lost after its silence limit and connected again. The fake now answers.
A desk is also only lost after three unanswered asks, not after time alone. Holding up Relay itself (busy or sleeping computer) used to drop working desks, because time passed while nothing was asked.
Issue 1214: x64 Linux uses jemalloc. Same bursts on one PC, two runs each, memory 45 s afterwards: glibc 604 and 658 MB, mimalloc 493 and 487, jemalloc 356 and 309. Pages a second were no lower with jemalloc.

## Tried and ruled out
- mimalloc: gives back less than jemalloc.
- Raising the silence limit: the fake would still have dropped, and a dead desk would show as live for longer.
- Trimming glibc on a timer: not needed once jemalloc gave memory back.

## Watch out
- arm64 Linux still uses glibc: jemalloc is built for one memory page size and arm64 computers differ. Not tried there.
- A fake that leaves out a sign-of-life answer looks like a flaky link. Check the fake before the timeout.
- Adding a dependency with cargo re-resolved unrelated crates in the native lock file; the two entries were added by hand.

In the code: native/modules/audio_mixers/src/drivers.rs (Silence, UNANSWERED), native/modules/audio_mixers/tests/common/fakes.rs (devstatus), native/relay-server/src/lib.rs (ALLOCATOR).
