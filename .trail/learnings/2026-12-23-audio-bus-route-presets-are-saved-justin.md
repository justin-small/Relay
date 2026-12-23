---
title: "Audio bus route presets are saved in the audio group, which the pre-service check lists as one kind of route"
author: Justin
date: 2026-12-23
branch: fix/fe-audit
cost: { minutes: 13, tokens: 242176 }
id: l-544aac9c
scope: repo
status: active
src: agent
touches:
  - app/static/netops.js
  - app/static/admin.js
  - app/static/screens.js
  - app/static/audiobus.js
  - app/static/relay-ui.js
  - app/static/aimodels.js
  - app/modules/ups/static/ups.js
  - app/modules/rf_monitor/static/rf_monitor.js
  - tests/js/fe_findings.test.mjs
  - tests/test_browser.py
---

## Decided
The presets on the Audio bus page use the same group name the server tests already use for audio, not the module's provider name. The pre-service check lists core presets by that group and shows the raw name as its label, so presets made by hand through the API and on the page appear together. NDI and Blackmagic keep their own preset controls, so the shared route editor shows presets only where a page asks for them.

## Watch out
Changing the group name orphans saved presets from the page and from a chosen expected preset in the check.

In the code: `presets: 'audio'` in app/static/audiobus.js; `presets()` in app/static/relay-ui.js; checks_view in native/relay-server/src/netops_routes.rs.
