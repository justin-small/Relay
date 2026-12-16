---
title: "expect() is banned in shipped Rust by a second Clippy pass, not by the shared lint table"
author: Justin
date: 2026-12-16
branch: ban-expect
cost: { minutes: 12, tokens: 159914 }
id: l-5d4026e0
scope: repo
status: active
src: agent
touches:
  - README.md
  - app/modules/lighting/static/lighting.css
  - app/modules/lighting/static/lighting.js
  - app/modules/lighting/templates/lighting.html
  - apps/mobile/.claude/settings.json
  - apps/mobile/.gitignore
  - apps/mobile/AGENTS.md
  - apps/mobile/LICENSE
  - apps/mobile/README.md
  - apps/mobile/app.json
---

## Decided
Justin asked (2026-12-15) for the existing expect() calls to be removed and kept from coming back. Native code is linted a second time on libraries and binaries only; the desktop shell warns through an attribute on its crate root.

## Tried and ruled out
Adding expect_used to the shared lint table: it flags several hundred calls in test helpers outside #[test] functions (the allow-in-tests setting does not reach them), needing an allow in about a hundred test files.

## Watch out
Plain `cargo clippy --all-targets` does not catch a new expect() in native code; CI and tests/run_all.py do. Examples and fuzz targets are not covered. Code behind a Windows or Linux cfg is only linted on that platform.

In the code: .github/workflows/tests.yml, tests/run_all.py, tests/test_clippy_lints.py, desktop/src-tauri/src/main.rs.
