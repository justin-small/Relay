---
title: "A browser test that times out leaves its server and LiveKit running, which then fails the intercom tests"
author: Justin
date: 2026-12-23
branch: fix/vid-audit
cost: { minutes: 1, tokens: 3126 }
id: l-53ce7cf0
scope: repo
status: active
src: agent
touches:
  - tests/run_all.py
  - tests/test_browser.py
  - native/modules/intercom/tests/supervisor.rs
---

## Decided
Treat a "port already in use" failure in the intercom supervisor test after a full run as a leftover, not a code fault, because a browser test that hit the runner's time limit leaves its relay-server and livekit-server running. Stop those two processes and rerun.

## Watch out
Rerun the browser test alone with a longer limit, because it took about 155 s on its own but passed the 300 s limit inside the parallel suite on a busy Mac.

In the code: tests/run_all.py --timeout, tests/test_browser.py, native/modules/intercom/tests/supervisor.rs (port 7881).
