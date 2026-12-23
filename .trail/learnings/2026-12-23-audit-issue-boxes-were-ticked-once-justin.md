---
title: "Audit issue boxes were ticked once on 2026-12-23, so check anything still unticked against the code"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 1, tokens: 1152 }
id: l-b7de0a53
scope: repo
status: active
replaces: l-1c82b290
src: agent
---

## Decided
Boxes for the video, captions, release, desks, frontend, tests, server and presentation findings were ticked on the word of the merged fix pull requests, because each pull request said its whole set was complete. The other areas were ticked only where the code change was seen on main, because no pull request claimed those sets.

## Tried and ruled out
Relying on tick boxes staying current, because merging a fix does not tick them. An unticked box does not prove the finding is open, because fix pull requests also fix findings that belong to other issues.

## Watch out
Finding a fix by issue number misses most of them, because one pull request spans many issues. Uncommitted work was not counted because it is not on main.

In the code: finding IDs such as CORE-nn in GitHub issue bodies.
