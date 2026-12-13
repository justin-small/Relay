---
title: A cargo mutation run in the Rust server workspace has to run in place
author: Justin
date: 2026-12-13
branch: audio-milestone
cost: { minutes: 30, tokens: 330298 }
id: l-8bbe842b
scope: repo
status: active
src: agent
touches:
  - native/modules/song_key/Cargo.toml
  - native/modules/song_key/src/key.rs
  - native/modules/song_key/src/wire.rs
  - native/modules/song_key/src/settings.rs
  - native/modules/song_key/src/rtp.rs
  - native/modules/song_key/src/midiport.rs
  - native/modules/song_key/src/service.rs
  - native/modules/song_key/src/routes.rs
  - native/modules/song_key/src/lib.rs
  - app/modules/song_key/templates/song_key.html
---

## Decided
Run cargo mutants with --in-place for crates that pull in relay-auth (directly or through relay-server or relay-audio).
## Tried and ruled out
The default copy mode builds only the native workspace, so files included from the app folder by relative path are missing and no mutant is tested ("cargo build failed in an unmutated tree").
## Watch out
In place edits the working files while it runs. Copy uncommitted files aside first and compare after, and do not edit them during the run.
In the code: native/relay-auth/src/db.rs include_str! of app/migrations.
