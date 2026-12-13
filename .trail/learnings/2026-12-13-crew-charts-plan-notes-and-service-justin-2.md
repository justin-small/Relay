---
title: "Crew charts, plan notes and service timing take what Planning Center actually returns, and ProPresenter 22 accepts placeholders"
author: Justin
date: 2026-12-13
branch: claude/planning-center-814-815-816-631
cost: { minutes: 1, tokens: 16476 }
id: l-8a8ddcb3
scope: repo
status: active
replaces: l-b37087ae
src: agent
touches:
  - tests/test_auth_live.py
  - native/relay-server/examples/relay-mock/others.rs
  - native/modules/propresenter/src/pclink.rs
  - native/modules/planning_center/src/client.rs
  - tests/_live.py
  - native/modules/propresenter/src/routes_ctl.rs
  - native/modules/propresenter/src/routes.rs
---

## Decided
The chart on crew phones is shown as Planning Center stores it, with a line when the service is in another key; only PDF files are passed on. Service timing is written from the plan the follower already holds, each time it changes, so it asks Planning Center for nothing extra and keeps no people. A plan item with no matched presentation becomes a placeholder in the ProPresenter playlist; ProPresenter 22 on the Mac took it and read it back, so the retry without placeholders is only a safety net.

## Tried and ruled out
Saving timing only once a service ends: nothing marks the end if the last item is left live. Transposing charts: not attempted.

## Watch out
A plan note's team relationship is a list, and asking to include teams returns no team records, so names come from the team catalog. The past plans checked (a few per service type) had no live start times at all, so timing has only been tested against a fake.

In the code: native/modules/planning_center/src/{chart,report,client}.rs, native/modules/propresenter/src/pclink.rs. Recorded pages in native/relay-server/tests/pages keep their old layout: admin.html files are one line, crew files are indented one space.
