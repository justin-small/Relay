---
title: "The Python server is deleted and only the Rust server remains, although the real-gear checks were not recorded as ticked"
author: Justin
date: 2026-12-05
branch: cutover-665
cost: { minutes: 1, tokens: 1269 }
id: l-da9f854a
scope: repo
status: active
replaces: l-4e9cc9f3
src: agent
touches:
  - native/relay-server/src/main.rs
  - native/modules/blackmagic/src/settings.rs
  - tools/stress.py
---

## Decided
Issue 665: the user asked to back up the Python application, check the routes one by one, and finish the cutover. The forwarding, the Python server and its wheels are removed. This replaces the earlier choice to keep Python until the real-gear checks were done.
In the code: git tag python-final holds the last version with Python. app/ keeps only templates, static files, migrations and module data that native/relay-server/src/main.rs serves from.

## Watch out
The real-gear issue (765) is closed, but the boxes in its description are unticked, so do not take the closure as proof any port was tried on real equipment.
An install upgraded from a Python release can look like it lost Blackmagic device names, drawings, connector notes, cables and Videohub presets: the old module had moved them from config.json into the core gear, ports, cables and routes tables in relay.db, and native/modules/blackmagic/src/settings.rs reads only config.json. The data is still in relay.db; nothing moves it back. Not fixed. Check other modules for the same pattern.
The old stress tool cannot load the pure Python app: its loaded mode needs the Rust server, so a before/after comparison with tools/stress.py is unloaded only, or uses the loaded figures recorded on the issues.
