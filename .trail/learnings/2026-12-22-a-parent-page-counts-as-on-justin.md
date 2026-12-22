---
title: "A parent page counts as on screen only once ProPresenter takes it, and only then does its timeout start"
author: Justin
date: 2026-12-22
branch: fix/parent-paging-1046
cost: { minutes: 24, tokens: 326159 }
id: l-84675d82
scope: repo
status: active
src: agent
touches:
  - native/modules/parent_paging/src/pager.rs
  - native/modules/parent_paging/src/lib.rs
  - native/modules/parent_paging/src/commands.rs
  - native/modules/parent_paging/src/routes.rs
  - app/modules/parent_paging/static/parentpaging.js
  - app/modules/parent_paging/templates/room.html
  - firmware/relay-display/main/paging_format.h
  - firmware/relay-display/main/paging_client.h
  - firmware/relay-display/main/paging_client.cpp
  - firmware/relay-display/main/paging_view.cpp
---

## Decided
Issue 1046. A page is "pending" (shown to people as "Not on screen yet") until its code is in what ProPresenter last accepted; the timeout counts from that moment, so a page waiting for the operator or a failing write is never dropped unseen. Brothers and sisters share a code, so one page keeps every room that asked and ends when the last says the parent arrived.
A write that got no answer is treated as unknown and followed by a clear. A refused or view-only write reached nothing, so it leaves no lasting warning.
In the code: pager.rs in native/modules/parent_paging (`up`, `doubt`, `up_at`, `askers`).

## Watch out
Switching the module off clears the message with a 3 s limit; a restart still may not. The panel's tap queue and result messages are only built for the 10-inch board, and were not tried on a panel: only the old CrowPanel was plugged into desktop-3f on 2026-12-22.
