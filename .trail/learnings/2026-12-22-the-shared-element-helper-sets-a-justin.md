---
title: "The shared element helper sets a property only when the element has it, and otherwise writes an HTML attribute"
author: Justin
date: 2026-12-22
branch: fix/1048-script-mismatch
cost: { minutes: 21, tokens: 262125 }
id: l-e9cdc2fc
scope: repo
status: active
src: agent
touches:
  - app/static/relay-ui.js
  - app/modules/ndi/templates/ndi.html
  - app/modules/blackmagic/static/blackmagic.js
  - native/modules/blackmagic/src/book.rs
  - native/modules/blackmagic/src/service.rs
  - app/modules/dante/static/dante.js
  - native/modules/dante/src/routes.rs
  - app/modules/audio_mixers/static/audio_mixers.js
  - native/modules/audio_mixers/src/routes.rs
  - tests/js/relay_ui.test.mjs
---

## Decided
Issue 1048: `class` and `for` map to their property names; any other key the element has no property for (colspan, maxlength, aria-*, data-*, list) is set as an attribute. Before this, those were silently lost.

## Watch out
A stand-in DOM in a JS test must declare the properties the page sets (type, value, src and so on), or the helper writes an attribute and the test reads nothing back.

In the code: app/static/relay-ui.js `el`; fake `Node_` classes in tests/js.
