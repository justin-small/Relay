---
title: "Worktrees that share one CARGO_TARGET_DIR can build against each other's crates"
author: Justin
date: 2026-12-23
branch: worktree-agent-a4dc89b7d8db438a8
cost: { minutes: 9, tokens: 147997 }
id: l-0f8ff76c
scope: repo
status: active
src: agent
touches:
  - native/relay-audio/src/bus.rs
  - native/relay-bus/crates/relay-bus/src/engine.rs
---

Cargo gives a workspace crate the same artifact names in every worktree, so with a shared target directory another
worktree's newer build looks fresh and yours links it: clippy then fails in files you did not touch (or passes on code
that is not yours). Touching sources is not enough while another build holds the lock. Date your own sources a few
minutes ahead (`touch -A 1500 native/relay-*/src/lib.rs ...`) so cargo rebuilds them inside its own locked run, then
`touch` them back.
