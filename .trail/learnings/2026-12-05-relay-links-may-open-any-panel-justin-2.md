---
title: "relay:// links may open any panel page but only ever navigate, and signing in still lands on home"
author: Justin
date: 2026-12-05
branch: main
cost: { minutes: 1, tokens: 1016 }
id: l-8a2a10aa
scope: repo
status: active
replaces: l-aa13045b
src: agent
touches:
  - app/templates/login.html
---

## Decided
- Issue 789: Justin chose to allow every core and module panel page. Nothing produces links yet; they are for hand-made links.
- A link is a bare relay://page. Anything extra (path, query, fragment, port, user) is ignored whole, because any web page can open one.
- An ignored link sent to a running app does not even bring the window forward.

## Tried and ruled out
- Making the sign-in form carry the # address so a signed-out link survives signing in: dropped, because Justin earlier preferred always landing on the home page.

## Watch out
- A new panel page must be added to the allow-list or its test fails.

In the code: `desktop/src-tauri/src/deeplink.rs` (`PAGES`), `tests/test_deep_links.py`, `app/templates/login.html`.
