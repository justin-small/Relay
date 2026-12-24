---
title: "ProPresenter 22 keeps macros, stage layouts and songs only in its workspace database on Windows too, so the CCLI list comes from its own CCLI log"
author: Justin
date: 2026-12-23
branch: feat/pro7-files
cost: { minutes: 28, tokens: 364404 }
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
2026-12-23, issue 1146: when only one of the key and original key is given, the song file gets both.

## Tried and ruled out
Creating macros and stage layouts by writing the old Configuration files: ProPresenter 22 on macOS leaves them untouched since install and keeps the live ones in a sqlite database of CRDT snapshots. Windows 22.1 has no such files at all. Writing that database was not attempted (fragile).
Writing only the user's key: ProPresenter 22 reads the missing original key as Ab, so a song in G showed every chord a semitone low (F#, B, C#). Fixture round trips did not catch it; only opening the file in ProPresenter did.

## Watch out
RVBible format is still unknown: no installed Bible on either computer. The Windows CCLI log has only been seen empty, so it is read as if it had the macOS shape.
In the code: macOS ~/Library/Application Support/RenewedVision/ProPresenter/CCLIData.json (dates are seconds from 2001); Windows %LOCALAPPDATA%\RenewedVision\ProPresenter\Logs\CCLIData.txt; native/relay-helper/src/propresenter.rs `ccli_log`.
Chords reach a stage screen only if the layout's text object has Chords ticked, which is off in the default layout and Relay has no way to set. Whether they draw on a live stage output has not been seen.
In the code: native/modules/propresenter/src/ppfile.rs build_song, music.user / music.original.
