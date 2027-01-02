---
title: "An action that can fail must say how it went in its summary sentence, because the timeline drops the detail"
author: Justin
date: 2027-01-02
branch: main
cost: { minutes: 12, tokens: 169030 }
id: l-e73fb25d
scope: repo
status: active
src: agent
touches:
  - native/modules/parent_paging/src/pager.rs
  - native/modules/parent_paging/src/routes.rs
  - app/modules/parent_paging/static/parentpaging.js
  - native/modules/parent_paging/tests/parent_paging.rs
  - native/modules/button_surface/src/routes.rs
  - tests/test_timeline_live.py
  - native/relay-server/src/timeline.rs
  - native/modules/button_surface/tests/button_surface.rs
  - native/relay-server/tests/panel_buttons.rs
  - tests/e2e/modules.e2e.ts
---

## Decided
The incident timeline keeps an audit entry's summary sentence and not its detail, so a success or failure recorded only in the detail looks the same to the operator (issue 1271).

## Watch out
"Accepted" is all Relay knows after a webhook or ProPresenter answers. Do not word it as done or on screen.

## In the code:
`from_audit` in native/relay-server/src/timeline.rs; `admin_press` in native/modules/button_surface/src/routes.rs.
