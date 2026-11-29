---
title: Issue 671 ports Lighting to Rust with the cue screen served by the module itself and a held connection per program that reconnects on its own
author: Justin
date: 2026-11-29
branch: main
cost: { minutes: 1, tokens: 1586 }
id: l-4857886d
scope: repo
status: active
src: agent
touches:
  - app/layout.py
  - docs/rust-server.md
---

## Decided
Issue 671: the Lighting module is a crate (`native/modules/lighting`) with one `Backend` trait and four programs behind it: Vista and Lightkey send OSC over a `Host::net()` UDP socket, QLC+ talks WebSocket over a routed TCP stream, TheLightingController speaks its line protocol over one. Settings are Python's (`programs`, the sealed `passwords` string written as `json.dumps` writes it, `pages`), so config.json loads unchanged, and the admin page, scripts, styles and permissions stay Python's. The layout schema Python keeps in core (`app/layout.py`) is `layout.rs` inside the crate, because Rust core has none.
The cue page is served by the module at `/lighting/screen?lighting=<page>&key=<key>` (like OBS's `/obs/screen`), because the Rust server has no `/screen` hook. A slide tag is `tag.action.light`; a board gets `board.widgets.lighting`, whose lit state reads each program's held copy since the data hook is not async.

## Tried and ruled out
Mocks for the programs: the fakes are a UDP receiver, a WebSocket server and a TCP server on loopback. A fake program is added with `backend::register`, as Python's tests added theirs to `BACKENDS`; each test file that does it is its own binary so the shared statics never cross.
Showing the route's own words on a failed connection (Python's `netsock.failure`): `RouteError` for a refused connect is a generic sentence, so a connect failure says the program's sentence; only a UDP socket that cannot be made says why.

## Watch out
Python's `round` is half-to-even and `int()` cuts toward zero; `layout.rs` and the level maths use `round_ties_even` and `as i64` for the same reason.
A page or program with no id is given a new one every time it is cleaned, so a property that cleans twice must give both an id.
A closure handed to `with(|link| ...)` cannot capture a `&'a str` of the caller: clone the cue id into the async block.
In the code: native/modules/lighting, docs/rust-server.md "Lighting cues (#671)".
