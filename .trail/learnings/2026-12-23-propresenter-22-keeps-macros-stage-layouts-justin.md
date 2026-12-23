---
title: "ProPresenter 22 keeps macros, stage layouts and songs only in its workspace database on Windows too, so the CCLI list comes from its own CCLI log"
author: Justin
date: 2026-12-23
branch: feat/pro7-files
cost: { minutes: 14, tokens: 257285 }
id: l-9b78d95c
scope: repo
status: active
src: agent
touches:
  - native/relay-helper/src/propresenter.rs
  - native/relay-helper/tests/end_to_end.rs
  - docs/helper.md
  - native/modules/propresenter/src/ccli.rs
  - native/modules/propresenter/src/songs.rs
  - native/modules/propresenter/src/lib.rs
  - native/modules/propresenter/src/routes_ctl.rs
  - app/modules/propresenter/templates/songs.html
  - app/modules/propresenter/static/ppsongs.js
  - native/modules/propresenter/tests/songs.rs
---

## Decided
Issue 1146 (2026-12-23): only the CCLI song list was built, read from the log ProPresenter itself writes, through the Relay Helper. Lyrics and sections are already readable through the network API; CCLI numbers of the library are not.

## Tried and ruled out
Creating macros and stage layouts by writing the old Configuration files: ProPresenter 22 on macOS leaves them untouched since install and keeps the live ones in a sqlite database of CRDT snapshots. Windows 22.1 has no such files at all. Writing that database was not attempted (fragile).

## Watch out
RVBible format is still unknown: no installed Bible on either computer. The Windows CCLI log has only been seen empty, so it is read as if it had the macOS shape.
In the code: macOS ~/Library/Application Support/RenewedVision/ProPresenter/CCLIData.json (dates are seconds from 2001); Windows %LOCALAPPDATA%\RenewedVision\ProPresenter\Logs\CCLIData.txt; native/relay-helper/src/propresenter.rs `ccli_log`.
