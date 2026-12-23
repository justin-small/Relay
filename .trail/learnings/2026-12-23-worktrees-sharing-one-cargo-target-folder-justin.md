---
title: "Worktrees sharing one Cargo target folder can test each other's binaries"
author: Justin
date: 2026-12-23
branch: worktree-agent-a1deb9af14550614e
cost: { minutes: 13, tokens: 40062 }
id: l-97cdbe61
scope: repo
status: active
src: agent
touches:
  - native/relay-server/tests/captions.rs
---

Decided: give a worktree its own CARGO_TARGET_DIR (an APFS clone, cp -cR, of the shared one costs little disk) before trusting a test result while another worktree builds. Ruled out: sharing native/target between agents working at once: a nextest run finished green without the tests just added, because another worktree's newer build of relay-server counted as fresh. Why: cargo names workspace crates the same in every worktree and judges freshness by file time. Watch out: after cloning, touch the .rs files so workspace crates rebuild.
