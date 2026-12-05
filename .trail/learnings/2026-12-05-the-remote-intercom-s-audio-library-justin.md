---
title: "The remote intercom's audio library needs extra build tools on Linux and a static C runtime on Windows"
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 9, tokens: 137562 }
id: l-7e6542f1
scope: repo
status: active
src: agent
touches:
  - native/.cargo/config.toml
  - tools/ci_webrtc_linux.sh
  - ".github/workflows/tests.yml"
  - docs/rust-server.md
  - AGENTS.md
---

## Decided
The linker flags for Windows and ARM Linux are committed in the workspace cargo config, because a build script cannot set them. CI installs a newer clang and the GLib headers on Linux. Both were found by reading the library's build script and LiveKit's own config while only a Mac was available, so CI on the pull request is the first real check.

## Watch out
Every build of the server needs these, not only builds with the remote intercom switched on, since the server links every module. The local mirror override used on this Mac lives in the same file, which is now tracked: do not commit the override.

In the code: native/.cargo/config.toml, tools/ci_webrtc_linux.sh, .github/workflows/tests.yml, native/modules/intercom_remote.
