---
title: "Check audit findings against the code, because issue tick boxes are never updated"
author: Justin
date: 2026-12-23
branch: main
cost: { minutes: 1, tokens: 859 }
id: l-1c82b290
scope: repo
status: active
src: agent
---

## Decided
To find open audit findings, gather every finding ID from all issues and check each against the code and the merged fix pull requests, because one area's findings are spread across many issues.

## Tried and ruled out
Trusting tick boxes or issue state: nobody ticks a box when a fix merges, and an issue stays open while any one of its findings is unfixed. Fix pull requests also fix findings belonging to other issues.

In the code: finding IDs such as PRES-nn in GitHub issue bodies.
