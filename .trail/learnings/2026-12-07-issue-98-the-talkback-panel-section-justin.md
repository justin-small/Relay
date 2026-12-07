---
title: "Issue 98: the Talkback panel section was mostly built by earlier issues; speakers and PIN wait for 96 and 97"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 8, tokens: 99512 }
id: l-31b3d0fb
scope: repo
status: active
src: agent
touches:
  - app/modules/talkback/static/talkback.js
  - app/modules/talkback/templates/talkback.html
  - tests/test_browser.py
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/talkback/tests/admin_page.rs
  - app/static/relay-ui.js
---

## Decided
Issue 98 only added what was missing to the existing lanes page: empty-state notes (no lane, no bus lane patched, bus off, key missing), a "transcription key set" line, and screen-reader/keyboard support (meter role, labels, per-lane button names). The speakers list and viewer PIN/link were left out because #96 and #97 are open and give them nothing to show.

## Tried and ruled out
Nothing was ruled out.

## Watch out
Recording pages with RELAY_RECORD_PAGES=1 writes compact JSON, but the committed files are indented one space: run `jq --indent 1 .` on the changed files or the diff is ~1000 lines. test_browser.py only walks the Talkback page if `talkback` is enabled in its Live config.

In the code: app/modules/talkback/static/talkback.js, tests/test_browser.py, native/relay-server/tests/pages/admin.html.*.json
