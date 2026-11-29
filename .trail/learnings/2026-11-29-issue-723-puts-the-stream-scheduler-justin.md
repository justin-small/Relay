---
title: "Issue 723 puts the stream scheduler in the Rust server, and the app's scheduler stands down by environment"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 12, tokens: 229557 }
id: l-778d0c91
scope: repo
status: active
src: agent
---

## Decided
Issue 723: the scheduler is `native/relay-server/src/scheduler.rs`, over window maths added to `relay_core::schedules` (`occurrences`, `windows`, `current_window`, `next_window`, `fmt_instant`). It reads config.json each tick (the file is re-read on change), so schedules saved by the app's Schedules page are seen within 5 seconds with no door between them. `/api/internal/captions/outside` no longer carries `schedule`, and `/api/internal/scheduler/poke` is gone: a saved time zone calls the Rust scheduler directly. The app's `Scheduler.tick` returns at once when `RELAY_RUST_CAPTIONS` is set (the same pattern as `RELAY_RUST_CREW`), so both do not open the audio.
## Tried and ruled out
Mutation testing `scheduler.rs` with `cargo mutants -p relay-server -- --test captions`: it rebuilds the whole workspace in a temp copy and does not finish in ten minutes. The window maths in relay-core was mutation tested; the four survivors are equivalent (a wider or narrower look-around that finds the same first window, and a zero-length window that validation forbids).
## Watch out
The scheduler tests move time by passing `now` to `tick` and cannot move the wall clock the route handlers use (`manual_stop` reads the injected clock), so each test builds its schedule around the real now. The test site's `Outside` must be an `AppOutside` with `set_scheduler`, not `Alone`, or the status shows no schedule.
In the code: `Scheduler::with_clock(settings, host, clock, demo)`, `tagacts::provide_capture(host, captions, scheduler)`, `tests/captions.rs` section "the scheduler (#723)".
