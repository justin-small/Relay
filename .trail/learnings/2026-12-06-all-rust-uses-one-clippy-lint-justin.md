---
title: "All Rust uses one Clippy lint set from the workspace, not the helper's own strict list"
author: Justin
date: 2026-12-06
branch: chore/standard-clippy
cost: { minutes: 42, tokens: 370417 }
id: l-ea1d6cb9
scope: repo
status: active
src: agent
touches:
  - native/Cargo.toml
  - native/clippy.toml
  - native/relay-show/src/screens.rs
  - native/modules/propresenter/src/follower.rs
  - native/modules/obs/src/machine.rs
  - native/modules/signage_web/src/lib.rs
  - native/modules/signage/src/store.rs
  - native/relay-server/src/accounts/page.rs
  - native/relay-server/src/show.rs
  - native/relay-server/tests/show.rs
---

## Decided
Justin, 2026-12-05: one lint set for every Rust crate, replacing the earlier "strict lints on relay-helper only" choice. `all` + `pedantic` plus unwrap_used, the unsafe and clone lints and allow_attributes_without_reason. Casts (cast_* and as_conversions), indexing_slicing, unreachable_pub, let_underscore_must_use and missing_debug_implementations stay off: thousands of hits, little defect value. About 16 more pedantic style lints are allowed workspace-wide, each to be turned on in a pass of its own. result_large_err stays on with large-error-threshold = 256 instead of ~45 per-file allows.

## Tried and ruled out
- max-fn-params-bools = 0 from the helper's clippy.toml: forces many signature changes.
- Applying every Clippy suggestion by script: it broke code (`x.clone()` inside json! macros flagged as redundant, clone_into on a borrowed string, unsizing Arc clones needing `as _`, `Type::default()` naming types that were not imported) and turned exact `.ends_with(".dat")` checks into case-insensitive ones.

## Watch out
- The first runs failed because the lint flags were not word-split in zsh, then because compile errors from bad fixes hid later crates' warnings; fix compile errors before trusting a warning count.
- desktop/src-tauri is its own workspace: it keeps a copy of the lint table and clippy.toml, and tests/test_clippy_lints.py fails when they drift. CI does not lint it.
- Test helper functions outside #[test] are not covered by allow-unwrap-in-tests: each test file allows unwrap_used at its top.

In the code: native/Cargo.toml [workspace.lints], native/clippy.toml, desktop/src-tauri/Cargo.toml [lints], tests/test_clippy_lints.py.
