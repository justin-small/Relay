---
title: "The network page answers with the last map while one search runs behind it, and database writes at startup wait instead of being refused"
author: Justin
date: 2026-12-26
branch: worktree-agent-a0b6e6713d4fbb5c1
cost: { minutes: 28, tokens: 94571 }
id: l-036cc795
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/network_routes.rs
---

## Decided
The network map took two seconds now and then because one request a minute did the search for announced devices itself, and that search listens for at least two seconds. The page now gets the last map while one refresh runs behind it. Only the very first map, a forced refresh, and server work that compares or alerts wait for the search. Names, notes, places and cables are read from the database on every answer, so what an operator just typed is never old.

A channel report from the sound card is sent once and not again until something changes, so a refused database write at startup leaves those channels out. The write now waits its turn instead of being retried.

## Tried and ruled out
Leaving the first map without announced devices to answer sooner: the page would show an incomplete network with nothing saying so. Keeping a finished pre-service check for a few seconds to share it: a person could then see a result older than their question, so people share only a check that began after they asked.

## Watch out
In the code: `Ctx::page_map`, `snapshot`, `search` and `read_map` in native/relay-server/src/network_routes.rs. A test holds a search open by passing its own `Scan`. In a transaction from `relay_core::db::write`, another write on the pool waits for it, up to the busy timeout, so keep every write inside the transaction.
