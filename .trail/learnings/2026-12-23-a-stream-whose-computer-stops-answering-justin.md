---
title: "A stream whose computer stops answering counts as still on air for ten minutes, then as off"
author: Justin
date: 2026-12-23
branch: worktree-agent-a45e35d4417f6d009
cost: { minutes: 23, tokens: 74691 }
id: l-8c154386
scope: repo
status: active
src: agent
---

## Decided
A control-network fault is not the stream ending: acting on "off" stopped the REAPER recording and fired the "off air" automation rules mid-service. "On air" is now three-valued (yes, no, cannot tell), and what acts on it keeps the last answer while it cannot tell. It gives up after ten minutes so a computer that was shut down does not leave things running for ever.

The OBS "start with Relay's Start" likewise retries only for 15 minutes, so a computer switched on hours later does not go live by surprise.

In the code: `StreamBoard::on_air` and `HeldAir` / `ON_AIR_HOLD_S` in relay-core `caps.rs`; `StreamStatus::on_air`; OBS `Timing::start_retry`.

## Tried and ruled out
Reading unknown as off (the old behaviour). Holding unknown for ever.

## Watch out
Anything new that reacts to the stream going off must read it through `HeldAir`. Not tried against a real OBS losing its network.
