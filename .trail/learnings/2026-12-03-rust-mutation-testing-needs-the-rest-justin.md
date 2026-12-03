---
title: Rust mutation testing needs the rest of the repository linked beside its temporary copy
author: Justin
date: 2026-12-03
branch: rust-module-parity
cost: { minutes: 9, tokens: 191522 }
id: l-bd30fcb0
scope: repo
status: active
src: agent
touches:
  - docs/rust-server.md
  - native/modules/alert_events/src/lib.rs
  - native/modules/alert_events/src/service.rs
  - native/modules/audio_mixers/src/lib.rs
  - native/modules/blackmagic/src/lib.rs
  - native/modules/blackmagic/tests/connection_test.rs
  - native/modules/blackmagic/tests/live.rs
  - native/modules/crew/src/lib.rs
  - native/modules/dante/src/lib.rs
  - native/modules/dante/src/service.rs
---

## Decided
Run mutation testing with a temporary directory that holds links to every top-level repository folder except the Rust one. The tool copies only the Rust workspace, and the code embeds files from the Python app, so without the links the unmutated build fails and no mutant is tested.

## Tried and ruled out
Running it as written in the working rules: the baseline failed on missing embedded files. For the shared core crate, testing only that crate also reports false survivors, because the server's tests are what exercise it.

## Watch out
Each parallel copy builds from scratch; turning debug info off keeps disk use manageable.

In the code:
- `D=<scratch>; mkdir -p $D/tmp; ln -sfn <repo>/app $D/tmp/app` (and the other top-level folders); then from `native/`: `TMPDIR=$D/tmp CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 cargo mutants ... --test-tool nextest`
- `include_bytes!("../../../../app/modules/propresenter/pro7/pro7.desc")` in `native/modules/propresenter/src/ppfile.rs`
- core: `-p relay-core --test-package relay-core,relay-server`
- changed lines only: `git diff --relative main...HEAD -- . ':!*/tests/*' > d.diff; cargo mutants --in-diff d.diff`
