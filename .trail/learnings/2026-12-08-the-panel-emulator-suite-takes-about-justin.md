---
title: "The panel emulator suite takes about 5 minutes with 8 workers and about 24 one at a time, and the update tests set the floor"
author: Justin
date: 2026-12-08
branch: main
cost: { minutes: 6, tokens: 74158 }
id: l-c914eeeb
scope: repo
status: active
src: agent
touches:
  - firmware/relay-display/tools/build_windows.py
  - firmware/relay-display/tests/conftest.py
---

## Decided
Measured 2026-12-08 on desktop-3f (12 cores): 112 tests in 5m27s with 8 workers; an earlier 102-test run took 23m58s, apparently serial. Compiles are under a minute each, so the emulator is where the time goes.
In the code: `firmware/relay-display/tools/build_windows.py test` already passes `-n 8 --dist loadfile`; `tests/test_update.py` alone is 327 s (one rollback setup is 185 s) because its fake Relay holds port 8100, so its classes cannot spread across workers.
## Watch out
`build_windows.py` builds every board in the pinned 5.4.4 container, but the JC8012P4A1C needs ESP-IDF 6.1.1, so it is built by hand in WSL.
