---
title: "relay:// links may open any panel page but only ever navigate"
author: Justin
date: 2026-12-05
branch: main
cost: { minutes: 5, tokens: 130785 }
id: l-aa13045b
scope: repo
status: active
src: agent
touches:
  - desktop/src-tauri/src/deeplink.rs
  - tests/test_deep_links.py
  - desktop/src-tauri/tauri.conf.json
  - desktop/src-tauri/src/main.rs
  - app/templates/login.html
  - desktop/README.md
  - app/static/admin.js
  - app/templates/admin.html
---

## Decided
- Issue 789: Justin chose to allow every core and module panel page (not a short everyday list, not just the home page). Nothing produces links yet; they are for hand-made links.
- A link is a bare relay://page. Anything extra (path, query, fragment, port, user) is ignored whole, because any web page can open one.
- An ignored link sent to a running app does not even bring the window forward.
- The sign-in form carries the page's # address through signing in, otherwise a link opened while signed out landed on the home page.

## Watch out
- A new panel page must be added to the allow-list or its test fails.
- In the code: desktop/src-tauri/src/deeplink.rs (PAGES), tests/test_deep_links.py, app/templates/login.html.
