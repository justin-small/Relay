---
title: "Lightkey and Vista send nothing back about what is on, so Relay says so instead of showing them unlit"
author: Justin
date: 2026-12-21
branch: fix/gear-testing
cost: { minutes: 15, tokens: 68526 }
id: l-792a018a
scope: repo
status: active
src: agent
touches:
  - app/modules/lighting/static/lighting.js
  - native/modules/lighting/src/tlc.rs
  - native/modules/propresenter/tests/fake/mod.rs
  - native/modules/propresenter/tests/control.rs
  - native/relay-server/examples/relay-mock/devices.rs
  - native/relay-server/examples/relay-mock/others.rs
  - tests/test_mock_devices_live.py
  - tests/test_sound_modules_live.py
  - native/modules/prodmesh_rta/tests/prodmesh_rta.rs
  - native/modules/propresenter/src/control.rs
---

## Decided
Feedback comes only from QLC+ and ShowXpress. For the others the Fire cues tab names the program and says its cues never light. The tab now re-reads what is on as long as it is in view. ShowXpress is asked again after Relay's own press, so a press shows at once even if the controller pushes nothing back to Relay.
The stand-ins copy what the real program was seen to do, including the awkward part, so a regression fails without the program. The slide stand-in's old-style Next follows what is highlighted in the window; the analyser stand-ins send the real message shape.

## Tried and ruled out
Lightkey 6.1.1 answered nothing over OSC, UDP or TCP; its documented feedback is MIDI only. Vista 3 with an OSC client set to a listener sent nothing when playback messages arrived; Bitfocus Companion's Vista module gets no feedback either.
Accepting the new request path and answering "done" without moving anything: the old code would still have passed.

## Watch out
ShowXpress was checked only against the fake: its Live API was off on this Mac. Real Lightkey feedback would need a virtual MIDI port and a mapping per cue. ProPresenter's /v1/trigger/next steps what is selected in its window; /v1/presentation/active/next/trigger steps what is live.

In the code: app/modules/lighting/static/lighting.js (follow, noteSilent), native/modules/lighting/src/tlc.rs (reread).
Slide controls have fakes in the server tests too, which match paths by text, so a changed path fails there and not in the module's tests. A new slide test must set the starting slide itself: the shared setup can leave the song on its last slide, where Next does nothing. A fake only repeats what was observed; recheck the real program after upgrading it.

In the code: native/modules/propresenter/tests/fake/mod.rs (step_trigger, also used by relay-mock), native/relay-server/examples/relay-mock/others.rs (rta_serve), native/relay-server/tests/command_center.rs and helper_propresenter.rs.
