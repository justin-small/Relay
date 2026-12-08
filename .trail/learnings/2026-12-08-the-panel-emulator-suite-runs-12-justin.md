---
title: The panel emulator suite runs 12 at once in under 4 minutes; a few screen tests still time out under load and pass alone
author: Justin
date: 2026-12-08
branch: faster-panel-tests
cost: { minutes: 38, tokens: 123514 }
id: l-c50d8199
scope: repo
status: active
replaces: l-c914eeeb
src: agent
touches:
  - firmware/relay-display/tests/seeds.py
  - firmware/relay-display/tests/test_update.py
  - firmware/relay-display/tests/conftest.py
  - firmware/relay-display/tools/build_windows.py
  - firmware/relay-display/tests/test_service_view.py
  - firmware/relay-display/README.md
  - firmware/relay-display/tests/test_caption_view.py
  - firmware/relay-display/tests/fake_relay.py
  - firmware/relay-display/tests/qemu.py
  - firmware/relay-display/tests/uart.py
---

## Decided
12 emulators, the build PC's thread count (6 cores): 3m40 against 5m47 with 6. The update tests got a port per boot so they run side by side. The longest files are handed out first.
Slow scrolling tests were waiting out the list's momentum: resting the finger 4 s before lifting took one from 60 s to 18 s.
In the code: `tools/build_windows.py test` (`--dist loadscope --no-loadscope-reorder`), `SLOW_FILES` in `tests/conftest.py`, `STILL` in `tests/test_caption_view.py`. The JC8012P4A1C builds there with WSL's ESP-IDF 6.1 (`NATIVE_IDF`).
## Tried and ruled out
Parallel update tests alone, at 8 workers: no faster (5m37 against 5m27), because the run is limited by CPU.
## Watch out
Full runs at 6, 8 and 12 workers can each fail a few tests on UART timeouts (service menu close, clock pane, caption snapshot); one 12-worker run passed all 112. Rerun the failures with `--workers 1 -k <name>` before treating them as real.
