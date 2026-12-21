---
title: "Videohub routing from Relay already works, both from the Blackmagic page and from core routes"
author: Justin
date: 2026-12-21
branch: feat/videohub-controller
cost: { minutes: 10, tokens: 135804 }
id: l-92ebde28
scope: repo
status: active
src: agent
touches:
  - tests/test_mock_devices_live.py
  - docs/mock-server.md
  - native/modules/blackmagic/src/service.rs
  - app/modules/blackmagic/static/blackmagic.js
  - app/static/relay-ui.js
---

## Decided
The reports of a refused Videohub route and of a missing router controller were checked on 2026-12-21 against relay-mock: both routing paths reach the fake router. Only an end-to-end check and a doc fix were added, no product code.
In the code: tests/test_mock_devices_live.py, issues 836 and 1017, HubRoutes in native/modules/blackmagic/src/service.rs.

## Tried and ruled out
Looking for a missing route applier: the module already registers one when it starts. What fixed the original refusal was not traced.

## Watch out
Not tried on a real router. The controller request was filed after the page could already route, so it may ask for something more, such as a separate panel.
