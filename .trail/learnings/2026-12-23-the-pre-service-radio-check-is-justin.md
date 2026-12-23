---
title: "The pre-service radio check is one Crew checklist that gets rewritten, with passing mics ticked, for an audio position chosen in settings"
author: Justin
date: 2026-12-23
branch: feat/rf-crew
cost: { minutes: 1, tokens: 1342 }
id: l-c79d6414
scope: repo
status: active
src: agent
---

## Decided
Relay has no built-in idea of an audio position, so the operator picks one. Checklist ticks are per person and per plan, so a pass is ticked for everyone in that position and a fail is left open; the pass or fail word is also in the item text, because a later plan shows the items unticked. The read-only level view is a Boards widget, which covers screens that show a board.

## Tried and ruled out
A signage playlist source for the levels: it would need its own public page, and a screen can already show a board.

## Watch out
Item text carries no readings on purpose, so an unchanged result keeps its item.

In the code: capability `crew.position` (CrewPosition), crew_checklists.source = 'rf_monitor', widget `rf_monitor.levels`, setting `audio`.
