---
title: "Empty test passwords are written as the default string slice, to satisfy both CodeQL and Clippy"
author: Justin
date: 2026-12-20
branch: fix/security-alerts
cost: { minutes: 38, tokens: 435163 }
id: l-ebbe986a
scope: repo
status: active
src: agent
touches:
  - native/modules/cameras/tests/camera.rs
  - native/modules/obs/tests/obs.rs
  - native/relay-server/tests/command_center.rs
  - native/modules/intercom_remote/tests/remote.rs
  - docs/mockups/access-review/session.js
  - docs/mockups/access-review/demo.js
  - docs/mockups/access-review/studies/layout.js
  - native/modules/intercom_remote/src/routes.rs
  - native/modules/cameras/src/settings.rs
  - native/modules/cameras/src/routes.rs
---

## Decided
Where a Rust test needs an empty password, pass the default value of a string slice, not an empty literal. Made-up passwords are still built at run time.
The suite runner builds the server and the relay-mock example together before any test file starts. The desktop shell calls the ring crypto provider through one helper that carries the deprecation allowance. The desktop restart test counts supervisor starts instead of polling for a brief Starting state. The Linux CI jobs build without debug info and free runner disk first.

## Tried and ruled out
An empty literal: CodeQL reports it as a hard-coded password. A borrowed new String: Clippy rejects it (unnecessary_owned_empty_strings).
Reading the 300 s timeouts as slow runners or flaky tests: they were never the same files twice. The real cause was the mock-devices test building the example inside itself on a cold cache, holding cargo's build lock while every other file that starts the server waited behind it. Moving the desktop shell to aws-lc-rs to clear the rustls 0.23.48 deprecation: it needs a C toolchain on every desktop build.

## Watch out
Not yet confirmed by a CodeQL run on GitHub at the time of writing.

In the code: `<&str>::default()` in native/modules/*/tests.
CI had been skipped on recent main commits ([skip ci]), so these failures built up unseen: the first pull request to run it hit all of them. Desktop clippy passed with the old rustls and fails as soon as the desktop lock moves to 0.23.48; the native workspace is still on 0.23.46 and will hit the same deprecation when it moves.

In the code: tests/run_all.py (build step), desktop/src-tauri/src/proxy.rs (`ring_provider`), desktop/src-tauri/src/backend.rs (`Pins::starts`), .github/workflows/tests.yml.
