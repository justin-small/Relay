---
title: "QLC+ extra controls are listed as ordinary cues, and its web API can drive more than we first thought"
author: Justin
date: 2026-12-15
branch: qlc-full-control
cost: { minutes: 13, tokens: 277186 }
id: l-efdfbb46
scope: repo
status: active
src: agent
touches:
  - native/modules/lighting/src/qlcplus.rs
  - app/modules/lighting/static/lighting.js
  - native/modules/lighting/tests/qlcplus.rs
  - native/modules/lighting/tests/zz_live_tmp.rs
  - tests/test_mock_devices_live.py
  - native/modules/lighting/src/backend.rs
  - native/modules/lighting/src/routes.rs
  - native/modules/lighting/src/layout.rs
  - native/modules/lighting/src/service.rs
  - native/modules/lighting/src/settings.rs
---

## Decided
Justin asked for complete QLC+ control (2026-12-14). Extra controls are listed as ordinary cues, one per action, so pages, permissions, audit and boards work unchanged. The grand master doubles as the blackout; "stop all" stops running functions one by one.
Justin moved the Mac to QLC+ 5.3.1 (2026-12-14); the church lighting computer is still on version 4. Relay has to treat the two as different web APIs.

## Tried and ruled out
- The earlier belief that the web API has no frame, page or blackout command was wrong: the 4.14.4 source drives frames, cue lists, clocks, audio triggers, animations and the grand master.
- XY pads and speed dials: the web API cannot drive them.
- Raw DMX channels and loading another project over the web: left out, since either can override or replace a running show.

## Watch out
- In design mode QLC+ ignores presses silently and the web API cannot report the mode: start it with -p.
- A button running function id 0 answers getWidgetFunction as having none.

In the code: native/modules/lighting/src/qlcplus.rs; handlers in QLC+ webaccess/src/webaccess.cpp.
- On 5, releasing a button (id|0) toggles a toggle button: confirmed against a real 5.3.1 with the church show. On 4 it does nothing.
- From 5.3.1 source, not run: frame disable argument is reversed, solo frames are typed "Solo Frame", animation commands are MATRIX_SLIDER not MATRIX_SLIDER_CHANGE and preset controls are gone.
- 5 has no -p and no -n; the port option is --web-port. Presses work without operate mode.

In the code: native/modules/lighting/src/qlcplus.rs.
