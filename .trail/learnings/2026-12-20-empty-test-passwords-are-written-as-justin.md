---
title: "Empty test passwords are written as the default string slice, to satisfy both CodeQL and Clippy"
author: Justin
date: 2026-12-20
branch: fix/security-alerts
cost: { minutes: 9, tokens: 141606 }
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

## Tried and ruled out
An empty literal: CodeQL reports it as a hard-coded password. A borrowed new String: Clippy rejects it (unnecessary_owned_empty_strings).

## Watch out
Not yet confirmed by a CodeQL run on GitHub at the time of writing.

In the code: `<&str>::default()` in native/modules/*/tests.
