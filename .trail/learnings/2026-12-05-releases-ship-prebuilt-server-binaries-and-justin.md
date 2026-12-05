---
title: "Releases ship prebuilt server binaries and no Python, so there are no release Python pins"
author: Justin
date: 2026-12-05
branch: rust-desktop-664
cost: { minutes: 1, tokens: 5522 }
id: l-7249f80a
scope: repo
status: active
replaces: l-f9b4148b
src: agent
touches:
  - ".github/workflows/release.yml"
  - ".github/workflows/tests.yml"
  - desktop/src-tauri/deny.toml
---

## Decided
Issue 664: the desktop app runs the server in its own process and the Linux service installs a prebuilt binary built in a Debian 12 container (so it also runs on Debian 12). PyInstaller and the release requirements files are gone; the dependency audit still covers the app's own requirements, npm and cargo. Because the desktop app now links the whole server, its licence policy must allow what the server uses: the NDI picture encoder's IJG licence is allowed only because packages carry the third-party notices.

## Tried and ruled out
Building the Linux server on the Ubuntu runner: the binary would need a newer glibc than Debian 12 has.

## Watch out
A new server dependency now has to pass both licence policies. A licence that asks for a credit needs its notices file added to what gets staged.

In the code: .github/workflows/release.yml (server job), tools/stage_files.py (NOTICES), desktop/src-tauri/deny.toml, native/deny.toml.
