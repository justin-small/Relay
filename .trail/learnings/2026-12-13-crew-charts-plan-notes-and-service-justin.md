---
title: "Crew charts, plan notes and service timing take what Planning Center actually returns, which was checked read-only against a real account"
author: Justin
date: 2026-12-13
branch: claude/planning-center-814-815-816-631
cost: { minutes: 15, tokens: 599555 }
id: l-b37087ae
scope: repo
status: active
src: agent
touches:
  - native/modules/planning_center/src/client.rs
  - native/modules/planning_center/src/follower.rs
  - native/modules/planning_center/src/rundown.rs
  - native/modules/planning_center/src/routes.rs
  - native/modules/planning_center/src/settings.rs
  - app/modules/planning_center/templates/admin.html
  - app/modules/planning_center/static/pcrundown.js
  - app/static/rundown.js
  - native/modules/crew/src/routes.rs
  - app/modules/crew/templates/crew.html
---

## Decided
The chart on crew phones is shown as Planning Center stores it, with a line when the service is in another key; only PDF files are passed on. Service timing is written from the plan the follower already holds, each time it changes, so it asks Planning Center for nothing extra and keeps no people. A plan item with no matched presentation becomes a placeholder in the ProPresenter playlist, retried without them if refused.

## Tried and ruled out
Saving timing only once a service ends: nothing marks the end if the last item is left live. Transposing charts: not attempted.

## Watch out
A plan note's team relationship is a list, and asking to include teams returns no team records, so names come from the team catalog. The past plans checked (a few per service type) had no live start times at all, so timing has only been tested against a table-driven fake. ProPresenter has not been tried with placeholders.

In the code: native/modules/planning_center/src/{chart,report,client}.rs, native/modules/propresenter/src/pclink.rs. Recorded pages in native/relay-server/tests/pages keep their old layout: admin.html files are one line, crew files are indented one space.
