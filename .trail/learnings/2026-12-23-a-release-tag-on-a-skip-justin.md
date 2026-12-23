---
title: "A release tag on a skip-ci commit is started by hand on the tag, and latest.json needs all four desktops"
author: Justin
date: 2026-12-23
branch: fix/rel-audit
cost: { minutes: 17, tokens: 113486 }
id: l-920b3be3
scope: repo
status: active
src: agent
touches:
  - ".github/workflows/release.yml"
  - ".github/workflows/tests.yml"
  - tools/release_tools.py
  - desktop/src-tauri/Cargo.lock
  - desktop/src-tauri/src/rollback.rs
  - desktop/src-tauri/src/updater.rs
  - desktop/src-tauri/src/backend.rs
  - desktop/src-tauri/src/main.rs
  - native/Cargo.toml
  - desktop/src-tauri/Cargo.toml
---

Decided: release.yml takes workflow_dispatch run with --ref <tag> (no tag input, so every checkout and GITHUB_REF_NAME use stays as it is for a tag push), because GitHub applies [skip ci] to the tag push too and nearly every main commit carries it. tests.yml also runs daily, since a skipped merge leaves main untested. release_tools.py latest-json refuses a release missing any of darwin-aarch64, darwin-x86_64, linux-x86_64, windows-x86_64: it only runs on a tag, so dropping a platform on purpose means editing PLATFORMS. The Ableton script ships as its own release zip (release_tools.py ableton-script) rather than inside the helper installers, so it is unit tested and Live users copy one folder. Not confirmed on GitHub: a dispatched release run.
rollback::on_launch runs before the single-instance plugin, so it takes a std File lock (logs/instance.lock) to tell "a second open" from "a launch of the update on trial". The lock must be released before anything that starts a successor: tauri's restart spawns the new process while the old one is alive, so RunEvent::Exit and roll_back release it. It lives in logs/ because Windows cannot copy a locked file and the state backup copies everything else.

A .deb/.rpm install is not updated in place: latest.json has no package key (the plugin falls back to the AppImage and dpkg rejects it) and a package install cannot be rolled back, so the app opens the release page. Signing the .deb was ruled out for that reason.

RunEvent::Exit is where the backend is stopped for Dock Quit, logout and Windows WM_ENDSESSION (tao calls loop_destroyed then exits); ExitRequested is never raised for those. tauri ignores prevent_exit for RESTART_EXIT_CODE.

## Decided
Issue 1099 (REL-15): after an import the server rewrites and seals config.json, so comparing it with the source can
never match again. `importdocker` keeps a mark (`imported-from`, a hash of the source config.json) in the state folder;
the same source then reports unchanged. Other settings of its own are replaced only with the first-run page's tick box,
keeping `config.json.before-import` (numbered, never overwritten).
Leave formatting alone; match the surrounding code by hand.

## Tried and ruled out
sha2 for the mark: a new dependency of relay-config also changes desktop/src-tauri/Cargo.lock. The std hasher is enough;
a mark that stops matching only brings back the offer to replace.
Running the formatter before the final test run: it rewrote over 900 files nobody had touched. Recovery was checking out untouched files and three-way merging the edited ones against a formatted copy of the original.

## Watch out
16 target languages in README is right: 17 entries in `relay_core::languages::TARGETS` include English, which is the
source. Issue 1099 said 17.
CI does not check formatting, so nothing warns that the tree is unformatted.

In the code: `cargo fmt` against `native/Cargo.toml` or `desktop/src-tauri/Cargo.toml`.
