---
title: "The running helper reloads its settings, only one runs, and capabilities name themselves so core never names a module"
author: Justin
date: 2026-12-13
branch: helper-636-637
cost: { minutes: 1, tokens: 4182 }
id: l-4b1de8a7
scope: repo
status: active
src: agent
touches:
  - native/relay-helper/tests/end_to_end.rs
  - native/relay-server/src/helperhub.rs
  - app/static/helpers.js
---

## Decided
Closing the helper issues turned up gaps the issue text did not list: pairing again did nothing to a helper already running (on Windows a refused one stayed dead until next sign-in), and running `relay-helper run` beside the installed one made two connections take over each other. So the helper watches its settings file and holds a lock beside it. The Helpers page is core and may not name a module, so each capability sends its own words for the page; the hub keeps them and a last-seen time for offline computers. Any module may use a helper (REAPER already does).

## Tried and ruled out
Friendly names in the page's script: core would name ProPresenter and REAPER. A background helper exiting when the lock is taken: launchd would restart it at once, so it waits.

## Watch out
The latest release (v2.0.0) predates the helper installers, so the Helpers page download links are dead until the next tag. Changes here are compiled and tested on macOS only; the Windows paths still need a real PC.
In the code: native/relay-helper/src/{client,config,main}.rs, native/relay-server/src/helperhub.rs, app/static/helpers.js.
