---
title: "Server route files that return a Response as their error need the large-error allowance, and ids are made without the rand crate"
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 11, tokens: 103803 }
id: l-c275feac
scope: repo
status: active
src: agent
touches:
  - tests/run_all.py
---

## Decided
New route files in the Rust server make their ids from the standard library's random hasher state, because the rand crate is only a dev-dependency of the server. A file whose helpers return `Result<_, Response>` starts with the same large-error allowance captions.rs has.
## Tried and ruled out
Adding rand as a normal dependency for an 8-hex schedule id: not needed for an id that only has to be unlikely to repeat (the route also re-rolls on a clash).
## Watch out
Clippy with warnings denied fails `result_large_err` on any new helper returning `Result<Value, Response>`; it shows up only in `tests/run_all.py`, not in a plain build.
In the code: `native/relay-server/src/schedules_routes.rs` (`new_id`, the inner allow), `tests/run_all.py`.
