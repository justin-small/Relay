---
title: "Upgrades from Relay 2.0 are real and must work: the old settings, schedules and recordings have to come across"
author: Justin
date: 2026-12-21
branch: docs/buildings-and-v2-upgrade
id: l-da1d306b
scope: repo
status: active
src: agent
touches:
  - docs/guide/src/16-upgrading.md
  - native/relay-server/src/captions.rs
  - native/relay-server/src/upgrade.rs
  - native/relay-server/tests/cutover.rs
  - native/relay-config/src/importdocker.rs
  - requirements.txt
---

## Decided
Justin, 2026-12-20, issue 1027: there are v2.0 users, so the upgrade from 2.0 must work. Work that only carries installs of unreleased builds forward is not needed.
v2.0 was the Python app in Docker with a config folder and no database or accounts; its data arrives through the first-run import.

## Tried and ruled out
- Reading the importer and its tests alone: they passed while 2.0 schedules never started captions and old recordings were hidden. Running the real v2.0.0 server, filling it through its own API and importing that folder found both.

## Watch out
A Python load-time rewrite of old settings is easy to lose in the Rust server. Check each one against what v2.0 actually saved.

In the code: native/relay-server/src/upgrade.rs, native/relay-config/src/importdocker.rs, tests/test_upgrade_v2.py. `git archive v2.0.0` into a temp folder, a venv from its requirements.txt, then run.py with RELAY_CONFIG set and RELAY_DEMO=1.
