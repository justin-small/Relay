---
title: "Leftovers from the Rust port are tracked in their own issues, and the docs and old checklists are not proof of what is still missing"
author: Justin
date: 2026-12-02
branch: main
cost: { minutes: 13, tokens: 205614 }
id: l-c3b3386d
scope: repo
status: active
src: agent
touches:
  - app/main.py
  - native/relay-server/src/modules.rs
---

## Decided
The user had every untracked leftover of the Rust conversion filed as its own issue and the older tracking issues updated, so that closing the module port issues does not hide what still has to happen before Python can be removed.

## Tried and ruled out
Listing gaps from the design doc, closed-issue checklists and earlier notes alone: several were already fixed by later pull requests (the captions live and stress runs, presence for Crew, signage sources). Matching every module route by string also gave false positives, because modules mount relative paths; the comparison is only useful for core routes.

## Watch out
Check a claimed gap against the code and the later merged pull requests before reporting it. A large set of core routes and pages was still Python with no issue tracking it.

In the code: issues #762 to #768, under #650; cutover blockers are listed in a comment on #665. Core routes are in app/main.py; compare their paths with strings under native/relay-*/src. Module switches are in native/relay-server/src/modules.rs.
