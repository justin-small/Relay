---
title: "The panel trims button text spacing only on real buttons, and re-recording page renders rewrites every record's layout"
author: Justin
date: 2026-12-23
branch: feat/ui-tips
cost: { minutes: 3, tokens: 1045 }
id: l-d2ea544c
scope: repo
status: active
src: agent
touches:
  - app/static/components.css
  - app/static/admin.css
---

## Decided
Text trimming applies to button elements only, because they centre their label at any height. A scoped stylesheet block is used on one component whose selectors keep the same weight.
## Tried and ruled out
Trimming link-styled buttons: they would sit top-aligned. Trimming pills and badges: their flex layout ignores it. Re-recording the page renders for a small markup change: it rewrote all the records in another layout, so only the changed markup was edited into the old ones.
## Watch out
A :has() rule that is not the subject needs a class on its right-hand part, or Chrome restyles the whole page on each insert. Browsers without scoped styles (Firefox before 146) show that component unstyled.
In the code: app/static/components.css, app/static/admin.css (.feedbox rule), native/relay-server/tests/pages/.
