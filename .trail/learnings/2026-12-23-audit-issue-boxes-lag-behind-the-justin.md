---
title: "Audit issue boxes lag behind the merged fixes, so check each finding in the code before ticking it"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 1, tokens: 974 }
id: l-dd4876ed
scope: repo
status: active
src: agent
---

## Decided
Check each unticked finding against the code before ticking it, because the fix pull requests do not tick boxes on the GitHub issues, so an open box does not mean the finding is unfixed.

## Tried and ruled out
Ticking from a pull request title or summary, because a pull request named for one area can fix findings listed under other issues and need not fix everything its name suggests.

## Watch out
Leave a partly met finding unticked and comment what is left, because a ticked box hides the rest: for example a CI job that type-checks but has none of the tests asked for. Ticking from code says nothing about real hardware.

In the code: finding ids look like XS-02 or FW-11, one "- [ ] ID done" line each in the issue body.
