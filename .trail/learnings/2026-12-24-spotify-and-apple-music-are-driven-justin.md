---
title: "Spotify and Apple Music are driven on the music Mac by the Relay Helper, and panels control them as button pages with no firmware change"
author: Justin
date: 2026-12-24
branch: feat/music-control
cost: { minutes: 41, tokens: 323110 }
id: l-643e813b
scope: repo
status: active
src: agent
touches:
  - native/relay-helper/src/music.rs
  - native/relay-helper/src/lib.rs
  - native/relay-helper/src/config.rs
  - native/relay-helper/src/client.rs
  - native/relay-helper/src/main.rs
  - native/relay-helper/tests/end_to_end.rs
  - native/relay-helper/tests/music.rs
  - native/modules/music/Cargo.toml
  - native/modules/music/src/lib.rs
  - native/modules/music/src/routes.rs
---

## Decided
Issue 1135: the helper controls the two apps with AppleScript (Mac only for now), so there is no account, web API or key.
On panels each player is a page of the Buttons view: the first button names the song, so no new firmware view was needed.

## Tried and ruled out
A new native panel view: more work and a firmware flash for what a button page already does. Spotify's web API: needs
sign-in and keys for what the local app already does.

## Watch out
A panel's button label holds about 50 bytes, so long song names are cut. Asking an AppleScript app its state must not
open it, and an app that is not installed fails at compile time, so each player is asked by its own script.

In the code: native/relay-helper/src/music.rs, native/modules/music (panel.rs, players.rs).
