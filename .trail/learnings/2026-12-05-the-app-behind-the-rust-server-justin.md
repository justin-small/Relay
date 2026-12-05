---
title: "The app behind the Rust server now stands down by itself, with no switches; deleting the Python code still waits for the real-gear checks"
author: Justin
date: 2026-12-05
branch: cutover-switches-665
cost: { minutes: 7, tokens: 317968 }
id: l-4e9cc9f3
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/modules.rs
  - native/relay-server/src/launch.rs
  - native/relay-server/src/main.rs
  - native/relay-server/tests/cutover.rs
  - desktop/src-tauri/src/backend.rs
  - app/audiobus_remote.py
  - app/main.py
  - app/modules/__init__.py
  - app/modules/crew/__init__.py
  - app/scheduler.py
---

## Decided
2026-12-05, issue 665: the user chose "prepare, keep Python" over deleting the Python server, because the real-gear checks (issue 765) are all still unticked. The opt-in switches for the Rust parts are gone: the Rust server serves everything with or without an app behind it, and an app behind it starts no module, stream schedule or mix report, so nothing is done twice.
In the code: Registry._start in app/modules/__init__.py is the stand-down; native/relay-server/src/modules.rs registers every module. The Options flags in relay-server stay only for in-process tests.

## Tried and ruled out
Guarding only the app's start-up: with an app behind it the module list and switch are still the app's, so switching a module on would have started the app's copy beside the server's.

## Watch out
This replaces the earlier choice to keep Crew, intercom, phones, alert events and NDI behind a switch until ported; they are ported now. The Rust server picks up a module switch flipped in the app only on its own schedule or restart.
