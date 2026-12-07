---
title: "Talkback runs a list of lanes; the old routes and state keys keep meaning the first lane, and ids count within a lane"
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 12, tokens: 325710 }
id: l-67da5616
scope: repo
status: active
src: agent
touches:
  - native/relay-core/src/caps.rs
  - native/relay-server/src/modcaps.rs
  - native/modules/talkback/src/settings.rs
  - native/modules/talkback/src/ring.rs
  - native/modules/talkback/src/service.rs
  - native/modules/talkback/src/routes.rs
  - native/modules/talkback/src/lib.rs
  - native/modules/talkback/tests/talkback.rs
  - app/modules/talkback/templates/talkback.html
  - app/modules/talkback/static/talkback.js
---

## Decided
Issue 842: settings are `{"lanes": [...]}` with a stable `id` per lane. An old `lane/backend/source_language` config loads as one lane `talkback` / "Talkback" and `Service::bind` writes it back with `replace` so the old keys go. The one-lane routes and the state's `settings`, `status`, `lines`, `last_seq` mean the first lane (or `?lane=<id>`), so `tests/test_talkback_live.py` and older pages keep working; `talk_lanes`, `totals`, `limits` are new. Line ids count within a lane (a global id made "lost" wrong), and lines and events carry `lane_id`/`lane_name`. The session cap is a new core `Transcription::max_sessions` (default 4); two lanes on one bus lane need `shared_ok` on both.
## Tried and ruled out
One shared ring with global ids: a busy lane would evict a quiet lane's text and `since`/`lost` would overcount. A new core name for the state's bus-lane list: state `lanes` already means the bus's lanes, so the Talkback lanes are `talk_lanes`.
## Watch out
Adding a module stylesheet changes the recorded admin page and `admin_page.rs` compares styles with it, so the page reuses `.meter` from admin.css. Re-recorded pages are written compact; reformat them with json indent=1 to keep the diff small.
In the code: native/modules/talkback/src/{settings,service,routes}.rs, native/relay-core/src/caps.rs
