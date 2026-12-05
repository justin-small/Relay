---
title: Moving the audio library past 0.18 will break the error handling for dropouts
author: Justin
date: 2026-12-05
branch: worktree-662-intercom-webhook-proxy
cost: { minutes: 1, tokens: 32424 }
id: l-d1cfb188
scope: repo
status: active
src: agent
touches:
  - native/relay-bus/crates/relay-bus-cpal/src/lib.rs
  - native/relay-bus/crates/relay-bus-cpal/Cargo.toml
---

## Decided
Nothing was changed or chosen by Justin. Checked upstream on 2026-12-04: no release after 0.18.2. Suggested waiting for a 0.18.3 rather than pinning a git branch, since fixes were still unreleased.

## Watch out
The next minor version (0.19, in development) removes the dropout error kind; dropouts are reported to the data callback instead, so the advisory count has to move there. It also renames play to start (deprecated, and clippy fails on warnings). Based on changelogs only, nothing was built against it.

In the code: error_handler and the two play() calls in native/relay-bus/crates/relay-bus-cpal/src/lib.rs. Upstream RustAudio/cpal: branch stable-0.18 holds compatible fixes, master is 0.19.
