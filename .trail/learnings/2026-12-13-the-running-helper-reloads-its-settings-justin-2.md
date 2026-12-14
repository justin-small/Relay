---
title: "The running helper reloads its settings, only one runs, and capabilities name themselves so core never names a module"
author: Justin
date: 2026-12-13
branch: helper-636-637
cost: { minutes: 29, tokens: 462377 }
id: l-f13beffa
scope: repo
status: active
replaces: l-4b1de8a7
src: agent
touches:
  - native/relay-server/src/helperhub.rs
  - app/static/helpers.js
  - tests/run_windows.py
  - native/relay-helper/src/listen.rs
  - native/relay-helper/src/propresenter.rs
  - native/relay-helper/src/lib.rs
  - native/relay-core/src/caps.rs
  - native/modules/propresenter/src/client.rs
  - native/modules/propresenter/src/settings.rs
  - native/modules/propresenter/src/routes.rs
---

## Decided
Closing the helper issues turned up gaps the issue text did not list: pairing again did nothing to a helper already running (on Windows a refused one stayed dead until next sign-in), and running a second helper beside the installed one made two connections take over each other. So the helper watches its settings file and holds a lock beside it. The Helpers page is core and may not name a module, so each capability sends its own words for the page; the hub keeps them and a last-seen time for offline computers. Any module may use a helper (REAPER already does).

Proved on the Windows PC with ProPresenter 22.1: song import (program open and closed), the API, closing it, and pairing while running. Relay ran on the Mac and the PC reached it through an SSH reverse tunnel; a throwaway fake Relay exercised the status and API calls, which no real route asks for.
Justin, 2026-12-13: the helper's status and api operations must be used by real Relay routes and a system, not only offered. Each ProPresenter computer may name a paired helper instead of an address, and then every request and the live status stream go through it.
The stream is carried as `listen` then repeated `next` calls (each waits a few seconds), so the helper protocol needs no unsolicited frames and Relay's existing stream splitter and stall check work unchanged.
In the code: native/modules/propresenter/src/client.rs (Via), native/relay-helper/src/listen.rs, Helpers::list / call_on in relay-core caps, test native/relay-server/tests/helper_propresenter.rs.

## Tried and ruled out
Friendly names in the page's script: core would name ProPresenter and REAPER. A background helper exiting when the lock is taken: launchd would restart it at once, so it waits.
A streaming frame type in the helper protocol: it needs hub routing and flow control for one user.
Adapting only some features (status, songs): every ProPresenter feature goes through one client, so switching its transport covers them all.

## Watch out
The latest release (v2.0.0) predates the helper installers, so the download links are dead until the next tag. The NSIS installer itself, sleep and sign-out have not been tried on the PC. To drive ProPresenter over SSH, start the helper from an interactive scheduled task under a headless console.
In the code: native/relay-helper/src/{client,config,main}.rs, native/relay-server/src/helperhub.rs, app/static/helpers.js.
Reading the helper list twice (who offers an operation, then who offers a newer one) must read the newer one second, or a helper that connects in between is shown as needing an update.
A core test may not name a module crate (tests/test_rust_modules.py): take the module from relay_server::modules::all().
ProPresenter answers can be pictures, so the helper carries bodies as base64 bytes, never as text.
